//! The worker's side of compaction (§5.11): when to compact, and doing it.
//!
//! Where to cut and what the summarizer reads is `compact`'s business. This is
//! the part that owns the history and talks to the provider.
//!
//! On its own, compaction happens before every request, not only before the
//! human's next message. An agent working through a task spends one turn on
//! dozens of calls, and the system prompt tells it that the length of a
//! conversation is never a reason to stop — so the window has to be looked
//! after in the middle of that turn too, and a request the provider refuses as
//! too long is compacted and sent again (`turn`).

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;
use crate::event::AgentEvent;
use crate::id::TurnId;
use crate::message::Message;
use crate::provider::{ProviderEvent, ProviderRequest};

use super::compact;
use super::turn::Worker;

/// A summary is a page, not a chapter. §5.11 shows it inside a divider, and a
/// summary that fills the context it freed has done nothing.
const SUMMARY_MAX_TOKENS: u32 = 8_000;

/// Characters per token for what the provider has not measured yet. Low on
/// purpose: code and Russian text come out denser than English prose, and an
/// estimate that errs towards full compacts a step early rather than a request
/// too late.
const CHARS_PER_TOKEN: usize = 3;

/// Fraction of input room at which the tool loop starts trimming older bulky
/// tool results and, if still above threshold, switches to a final tool-less
/// synthesis step so web-research turns never hit a context-overflow error.
pub(super) const TOOL_BUDGET_RATIO: f32 = 0.82;

/// Minimum character length for an older `ToolResult` to be eligible for trimming.
const TRIM_THRESHOLD_CHARS: usize = 600;
/// Prefix characters kept when trimming an older bulky `ToolResult` so page
/// URLs, titles, and key headers remain visible to the model.
const TRIM_KEEP_HEAD_CHARS: usize = 280;

impl Worker {
    /// §6.1.1 says the context will be compacted on its own. This is where.
    ///
    /// The window has to hold the answer as well as the request: providers
    /// refuse a request whose input and `max_tokens` do not fit together. So
    /// the line is drawn at a share of what the window leaves for input, not of
    /// the whole window — with a 64k answer in a 200k window, 90% of the whole
    /// is already past the point of refusal.
    pub(super) async fn compact_if_full(&mut self, turn: &TurnId, cancel: &CancellationToken) {
        if !self.shared.state.lock().unwrap().auto_compact {
            return;
        }
        let Some(limit) = self.compact_limit() else {
            return;
        };

        // Checked before compacting rather than letting `compact` complain:
        // nobody pressed anything, so there is nothing to answer.
        if self.context_needed() >= limit && compact::plan(&self.history).is_some() {
            self.compact(cancel, Some(turn)).await;
        }
    }

    /// How full the window may get before it is compacted on its own.
    ///
    /// `None` for a window no bigger than the answer it has to hold: nothing
    /// a summary could fix, and compacting at every step would not change
    /// that.
    pub(super) fn compact_limit(&self) -> Option<u32> {
        let room = self.context_max().saturating_sub(self.answer_room());
        (room > 0).then_some((room as f32 * compact::AUTO_RATIO) as u32)
    }

    /// Threshold (~82% of input room) for proactive tool-result trimming and
    /// graceful tool-less synthesis during deep search/tool loops.
    pub(super) fn tool_budget_limit(&self) -> Option<u32> {
        let room = self.context_max().saturating_sub(self.answer_room());
        (room > 0).then_some((room as f32 * TOOL_BUDGET_RATIO) as u32)
    }

    /// How many tokens the history takes in the next request.
    ///
    /// What the provider measured with its last answer, plus an estimate for
    /// what came after it: the results of the calls in that answer, a message
    /// from the human. When a provider has not yet reported input usage (`0`),
    /// estimates from the entire history so local/zero-usage endpoints still
    /// trigger context protection before overflowing.
    pub(super) fn context_needed(&self) -> u32 {
        let measured = self.usage.snapshot(0).context_used;
        let unmeasured = if measured == 0 {
            self.history.as_slice()
        } else {
            self.history.get(self.measured..).unwrap_or_default()
        };
        let estimated = compact::weight(unmeasured) / CHARS_PER_TOKEN;
        measured.saturating_add(u32::try_from(estimated).unwrap_or(u32::MAX))
    }

    /// Whether `history` contains at least one `ToolResult` block.
    pub(super) fn has_tool_results(&self) -> bool {
        self.history.iter().any(|m| {
            m.content
                .iter()
                .any(|b| matches!(b, crate::message::ContentBlock::ToolResult { .. }))
        })
    }

    /// Compactly trims older bulky `ToolResult` blocks (preserving their head
    /// with URLs/titles) to reclaim context before hitting the window ceiling.
    ///
    /// `keep_last_messages` protects the most recent message(s) (typically the
    /// tool batch that just returned) while evicting older fetched pages first.
    pub(super) fn trim_older_tool_results(
        &mut self,
        turn: &TurnId,
        keep_last_messages: usize,
        threshold_chars: usize,
    ) -> usize {
        let end = self.history.len().saturating_sub(keep_last_messages);
        let mut freed_chars = 0usize;
        let mut freed_in_measured = 0usize;

        for (idx, msg) in self.history[..end].iter_mut().enumerate() {
            for block in &mut msg.content {
                if let crate::message::ContentBlock::ToolResult { content, .. } = block {
                    let orig_chars = content.chars().count();
                    if orig_chars <= threshold_chars {
                        continue;
                    }
                    let head: String = content.chars().take(TRIM_KEEP_HEAD_CHARS).collect();
                    let replacement = format!(
                        "{}\n… [trimmed earlier tool result to preserve context, {orig_chars} chars total]",
                        head.trim_end()
                    );
                    let new_chars = replacement.chars().count();
                    if new_chars < orig_chars {
                        let delta = orig_chars - new_chars;
                        freed_chars += delta;
                        if idx < self.measured {
                            freed_in_measured += delta;
                        }
                        *content = replacement;
                    }
                }
            }
        }

        if freed_chars > 0 {
            // Earlier history changed, so prefix-bound thinking signatures must
            // be dropped and the rewritten history persisted for resume.
            crate::message::strip_thinking(&mut self.history);
            self.persist_history(Some(turn));
        }
        if freed_in_measured > 0 {
            let freed_tokens = u32::try_from(freed_in_measured / CHARS_PER_TOKEN).unwrap_or(u32::MAX);
            self.usage.shrank_by(freed_tokens);
        }

        freed_chars
    }

    /// Enforces the ~82% tool-loop context budget before another tool-calling step.
    ///
    /// Tries lightweight eviction of older bulky `ToolResult` messages first, then
    /// full compaction if enabled and feasible. Returns `Some((used, limit))` only
    /// when context remains at or above the budget threshold, signalling the turn
    /// to emit [`AgentEvent::ContextBudgetReached`] and run a final synthesis step
    /// without tools.
    pub(super) async fn enforce_tool_context_budget(
        &mut self,
        turn: &TurnId,
        cancel: &CancellationToken,
    ) -> Option<(u32, u32)> {
        let limit = self.tool_budget_limit()?;
        if self.context_needed() < limit {
            return None;
        }

        // First reclaim space by trimming older bulky tool results while keeping
        // the latest batch intact.
        self.trim_older_tool_results(turn, 1, TRIM_THRESHOLD_CHARS);
        if self.context_needed() < limit {
            return None;
        }

        // Next, if auto-compaction is enabled and history is long enough, compact.
        let auto_compact = self.shared.state.lock().unwrap().auto_compact;
        if auto_compact && compact::plan(&self.history).is_some() {
            self.compact(cancel, Some(turn)).await;
            if self.context_needed() < limit {
                return None;
            }
        }

        let used = self.context_needed();
        (used >= limit).then_some((used, limit))
    }

    /// Aggressive fallback trim across all tool results (including the latest
    /// message) when the provider rejects a mid-turn request as too long and
    /// normal compaction cannot run.
    pub(super) fn emergency_trim_all_tool_results(&mut self, turn: &TurnId) -> usize {
        self.trim_older_tool_results(turn, 0, 400)
    }

    /// "Compact" (§5.11). Says whether the history was replaced.
    ///
    /// `turn` is the turn it happens inside, if any. The replaced history is
    /// written down under it, so that a copy made up to that turn (§9) keeps
    /// the rest of the turn too; between turns it gets a name of its own.
    pub(super) async fn compact(
        &mut self,
        cancel: &CancellationToken,
        turn: Option<&TurnId>,
    ) -> bool {
        // Inside a turn it was the window filling up; between turns the human
        // asked for it.
        let trigger = if turn.is_some() { "auto" } else { "manual" };
        self.shared
            .inform(
                crate::plugin::hooks::HookEvent::PreCompact,
                trigger,
                serde_json::json!({ "trigger": trigger }),
                cancel,
            )
            .await;
        let Some(plan) = compact::plan(&self.history) else {
            // A button that silently does nothing is an interface lying about
            // state (§0), so this is said out loud even though nothing broke.
            self.emit(AgentEvent::Error {
                code: "nothing_to_compact".into(),
                message: "the conversation is still too short to compact".into(),
                retryable: false,
            });
            return false;
        };

        // Measured before the summarizing request, which is a conversation of
        // its own and would otherwise be the thing the ring reports.
        let context_max = self.context_max();
        let before = self.usage.snapshot(context_max).context_used;

        let summary = match self.summarize(&plan, cancel).await {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => {
                self.emit(AgentEvent::Error {
                    code: "compact_failed".into(),
                    message: "the summarizing model returned nothing".into(),
                    retryable: true,
                });
                return false;
            }
            Err(_) if cancel.is_cancelled() => return false,
            Err(err) => {
                self.emit(AgentEvent::Error {
                    code: err.code(),
                    message: err.to_string(),
                    retryable: err.is_retryable(),
                });
                return false;
            }
        };

        let kept = self.kept_skills(&plan.skills);
        let todos = self.shared.todos.snapshot();
        let contract = self.shared.contract.snapshot().map(|s| s.contract);
        let todos_chars = if todos.is_empty() {
            0
        } else {
            compact::KEPT_TODOS_HEADER.chars().count()
                + 1
                + super::todos::format_summary(&todos).chars().count()
        };
        let contract_chars = contract.as_ref().map_or(0, |c| {
            compact::KEPT_CONTRACT_HEADER.chars().count()
                + 1
                + crate::contract::format_summary(c).chars().count()
        });
        let kept_chars: usize = kept.iter().map(|t| t.chars().count()).sum::<usize>()
            + todos_chars
            + contract_chars;
        let freed = compact::freed(before, &plan, summary.chars().count() + kept_chars);

        self.history = compact::rebuilt_with_state(
            &summary,
            &kept,
            &todos,
            contract.as_ref(),
            plan.tail,
        );
        if !todos.is_empty() {
            self.shared.todos.clear_pending_note();
        }
        if contract.is_some() {
            self.shared.contract.clear_pending_note();
        }
        self.compacted = true;
        // On a resumed session before the first provider response (`before == 0`),
        // leave `self.measured` as-is so auto-compaction keeps estimating from
        // the unmeasured history.
        if before > 0 {
            self.measured = self.history.len();
        }
        self.persist_history(turn);

        self.usage.shrank_by(freed);
        self.emit(AgentEvent::ContextCompacted { summary, freed });
        // The ring and §6.1.1's bar both read the context, and both would go
        // on insisting it is full until the next answer without this.
        let usage = self.usage_snapshot();
        self.emit(AgentEvent::UsageUpdated { usage });
        true
    }

    /// §5.11: the summary can be rewritten before the conversation continues.
    pub(super) fn edit_summary(&mut self, text: String) {
        if !self.compacted || self.history.is_empty() {
            return self.emit(AgentEvent::Error {
                code: "no_summary".into(),
                message: "there is no summary to edit".into(),
                retryable: false,
            });
        }
        let kept = compact::kept_skills(&self.history);
        let todos = self.shared.todos.snapshot();
        let contract = self.shared.contract.snapshot().map(|s| s.contract);
        let tail = self.history.split_off(1);
        self.history =
            compact::rebuilt_with_state(&text, &kept, &todos, contract.as_ref(), tail);
        if self.measured > 0 {
            self.measured = self.history.len();
        }
        self.persist_history(None);
        self.emit(AgentEvent::SummaryEdited { summary: text });
    }

    /// The blocks that bring `names` back after a summary, read from the
    /// skills' files now. A skill that has gone since it was loaded stays gone.
    fn kept_skills(&self, names: &[String]) -> Vec<String> {
        if names.is_empty() {
            return Vec::new();
        }
        let catalog = self.shared.skills.scan();
        let texts: Vec<String> = names
            .iter()
            .filter_map(|name| catalog.get(name))
            .filter_map(|skill| crate::skills::activate::content(skill).ok())
            .map(|(text, _)| text)
            .collect();
        if texts.is_empty() {
            return Vec::new();
        }
        std::iter::once(compact::KEPT_SKILLS_HEADER.to_string())
            .chain(texts)
            .collect()
    }

    fn persist_history(&self, turn: Option<&TurnId>) {
        if let Some(recorder) = &self.shared.recorder {
            // Between turns nobody spoke, but the journal is keyed by turn, and
            // the replacement needs a name of its own to be cut at later.
            let turn = turn.cloned().unwrap_or_else(TurnId::new);
            recorder.replaced_history(&turn, &self.history);
        }
    }

    pub(super) fn context_max(&self) -> u32 {
        let model = self.shared.state.lock().unwrap().model.clone();
        self.shared.model_info(&model).context_max
    }

    /// Asks a model to write the record the agent will wake up with.
    ///
    /// A conversation of exactly one message: the transcript. No tools, no
    /// thinking, no effort — §8 promises this works with a weak local model
    /// too, and the fewer features a request leans on, the more models answer
    /// it.
    async fn summarize(
        &mut self,
        plan: &compact::Plan,
        cancel: &CancellationToken,
    ) -> Result<String, ProviderError> {
        let model = {
            let state = self.shared.state.lock().unwrap();
            self.shared
                .settings
                .compact_model_or(&state.model)
                .to_string()
        };
        let info = self.shared.model_info(&model);

        let request = ProviderRequest {
            model,
            system: compact::system(),
            messages: vec![Message::user_text(plan.transcript.clone())],
            tools: Vec::new(),
            max_tokens: info.max_output.min(SUMMARY_MAX_TOKENS),
            effort: None,
            thinking: false,
        };

        let mut stream = self.open_stream(request, cancel).await?;
        let mut summary = String::new();
        // A routing provider says which model it chose before anything else of
        // the reply, so the usage events below are priced by it.
        let mut pricing = info.effective_pricing();
        let mut counts = crate::usage::TokenCounts::default();
        let mut cost = None;
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    self.shared.budget.record(counts, pricing, cost);
                    return Err(ProviderError::Network("compaction cancelled".into()));
                }
                item = stream.next() => match item {
                    None => break,
                    Some(Ok(ProviderEvent::TextDelta { text, .. })) => summary.push_str(&text),
                    Some(Ok(ProviderEvent::Routed { provider, model, .. })) => {
                        pricing = self
                            .shared
                            .pricing_of(Some(&(provider, model)), info.effective_pricing());
                    }
                    Some(Ok(ProviderEvent::MessageStart { usage, .. })) => {
                        counts.merge(usage);
                    }
                    // The summary costs money like anything else, and §7.1
                    // shows the money.
                    Some(Ok(ProviderEvent::MessageDelta { usage, .. })) => {
                        counts.merge(usage);
                    }
                    Some(Ok(ProviderEvent::Cost { usd })) => cost = Some(usd),
                    Some(Ok(ProviderEvent::AsideUsage { usage, pricing, cost })) => {
                        self.usage.record_aside_for(
                            crate::usage::SpendKind::Decision,
                            usage,
                            pricing,
                        );
                        self.usage.reconcile_cost_for(
                            crate::usage::SpendKind::Decision,
                            usage,
                            pricing,
                            cost,
                        );
                        self.shared.budget.record(usage, pricing, cost);
                    }
                    // The rest of the blocks: a summary has no feed to show
                    // them in, and the routed model is not shown either.
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        self.shared.budget.record(counts, pricing, cost);
                        return Err(err);
                    }
                },
            }
        }
        self.usage
            .record_aside_for(crate::usage::SpendKind::Other, counts, pricing);
        self.usage.reconcile_cost_for(
            crate::usage::SpendKind::Other,
            counts,
            pricing,
            cost,
        );
        self.shared.budget.record(counts, pricing, cost);
        Ok(summary)
    }
}
