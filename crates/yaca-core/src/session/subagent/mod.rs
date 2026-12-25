//! A subagent: a persistent conversation of its own held inside a parent
//! session, driven through the `Task` tool.
//!
//! Each subagent has a stable [`SubagentId`] and keeps its conversation history,
//! read-file registry, loaded deferred tools, named agent role and model choice
//! across turns. Messages from the lead agent arrive as "Message from lead
//! agent" entries; the lead agent receives each reply together with the
//! subagent's id and may send follow-up messages whenever more work is needed.
//!
//! What it may do is what the agent may do. Its calls go through the same
//! [`Caller`] — the same question to the human under the same mode (§5.7,
//! §8), the same checkpoint before a command (§5.8), the same row with its
//! diff — so nothing reaches the working tree by a second road with rules of
//! its own. What it does not share is the registry of read files: what a
//! subagent read went into its conversation, and the lead agent still has to
//! read a file itself before editing it.
//!
//! Streaming [`AgentEvent::SubagentMessage`], [`AgentEvent::SubagentTextDelta`],
//! [`AgentEvent::SubagentThinkingDelta`], child [`AgentEvent::ToolCallStarted`]
//! rows (`parent`) and [`AgentEvent::SubagentUsage`] let the interface render
//! a live read-only side chat for each subagent as a pure projection of the
//! event stream.

pub(crate) mod store;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::agents::AgentDef;
use crate::error::{ProviderError, ToolError};
use crate::event::{AgentEvent, TsMillis};
use crate::id::{CallId, SubagentId, TurnId};
use crate::intent::Intent;
use crate::message::{strip_thinking, ContentBlock, Message};
use crate::provider::ProviderRequest;
use crate::usage::{Pricing, SpendKind, TokenCounts};

use self::store::{SubagentHandle, SubagentSession};
use super::accumulator::{Accumulator, Completion};
use super::calls::{Caller, ModelPick};
use super::prompt;

pub(crate) use self::store::SubagentStore;

/// How many requests a subagent may make in one turn before it has to report.
///
/// The lead agent has no such limit, because the human reads its every
/// message. A subagent stuck going round the same files would run until the
/// window or the money ran out, and a step that honestly needs more than this
/// was too wide to hand over in one message.
pub const MAX_STEPS: usize = 100;

/// The ceiling on one answer, as for the agent: a subagent writes files too.
const MAX_OUTPUT_TOKENS: u32 = 64_000;

/// How much of a report reaches the lead agent. The reason to send a subagent
/// is to keep the lead agent's window clear, and a report that pastes every
/// file it read undoes that.
const REPORT_MAX_BYTES: usize = 40_000;

/// Prefix framing every message sent by the lead agent in the subagent's model
/// history, so multi-turn subagents always know they are speaking with the lead
/// agent rather than directly with the human.
pub const LEAD_MESSAGE_PREFIX: &str = "[Message from lead agent]";

const OUT_OF_STEPS: &str = "You have used all the steps you had for this message. Do not call \
     any more tools: write your final report to the lead agent now from what you have done and \
     found, and say plainly what is left undone or unchecked.";

/// Formats a prompt/follow-up as a lead-agent message for the subagent's model history.
pub(crate) fn format_lead_message(text: &str) -> String {
    format!("{LEAD_MESSAGE_PREFIX}\n{text}")
}

pub type LedgerEntry = (SpendKind, TokenCounts, Pricing, Option<f64>);

/// What subagents and auxiliary models spent, waiting for the session to count it.
///
/// The usage meter belongs to the session's worker alone, and the calls of a
/// batch — several subagents and Decision calls among them — run side by side.
/// They write here tagged by category, and the worker counts it once the batch
/// is back.
#[derive(Debug, Default)]
pub struct Ledger {
    entries: Mutex<Vec<LedgerEntry>>,
    budget: Option<Arc<crate::session::budget::BudgetTracker>>,
}

impl Ledger {
    pub(crate) fn with_budget(budget: Arc<crate::session::budget::BudgetTracker>) -> Self {
        Ledger {
            entries: Mutex::default(),
            budget: Some(budget),
        }
    }

    pub fn add(&self, counts: TokenCounts, pricing: Pricing, cost: Option<f64>) {
        self.add_as(SpendKind::Subagent, counts, pricing, cost);
    }

    pub fn add_as(&self, kind: SpendKind, counts: TokenCounts, pricing: Pricing, cost: Option<f64>) {
        if let Some(budget) = &self.budget {
            budget.record(counts, pricing, cost);
        }
        self.entries
            .lock()
            .unwrap()
            .push((kind, counts, pricing, cost));
    }

    pub fn take(&self) -> Vec<LedgerEntry> {
        std::mem::take(&mut *self.entries.lock().unwrap())
    }
}

/// The result of a completed subagent turn.
pub(crate) struct SubagentReply {
    pub(crate) subagent_id: SubagentId,
    pub(crate) report: String,
}

/// Validated, registered subagent ready to execute a lead-agent message.
pub(crate) struct PreparedSubagent {
    pub(crate) id: SubagentId,
    handle: SubagentHandle,
    fallback_notice: Option<String>,
}

/// What a `Task` (or forked `Skill`) call starts or continues a subagent with.
#[derive(Clone)]
pub struct Subagents {
    /// The lead agent that is sending the message.
    pub(super) sender: Caller,
    turn: TurnId,
    /// The `Task` row: the subagent's tool rows for this turn are drawn under it.
    pub(super) row: CallId,
    /// Optional caption of the `Task` call, used to title the side chat.
    pub(super) title: Option<String>,
}

impl Subagents {
    pub(super) fn new(
        sender: Caller,
        turn: TurnId,
        row: CallId,
        title: Option<String>,
    ) -> Self {
        Subagents {
            sender,
            turn,
            row,
            title,
        }
    }

    /// The named agent `name` stands for, or the reason there is none.
    pub(crate) fn agent(&self, name: Option<&str>) -> Result<Option<AgentDef>, ToolError> {
        let Some(name) = name else { return Ok(None) };
        let all = &self.sender.shared.agents;
        if let Some(def) = all.iter().find(|d| d.name == name) {
            return Ok(Some(def.clone()));
        }
        let known: Vec<&str> = all.iter().map(|d| d.name.as_str()).collect();
        Err(ToolError::failed_with(
            format!("no agent named `{name}`"),
            if known.is_empty() {
                format!("No agent named `{name}`: this session has no named agents. Call Task without `agent`.")
            } else {
                format!(
                    "No agent named `{name}`. The agents are: {}. Call Task with one of them, or without `agent`.",
                    known.join(", ")
                )
            },
        ))
    }

    /// The model `Task`'s `model` names, or the reason there is none. Checked
    /// before anything starts: the id came from the human, so a wrong one is
    /// the model's to fix, not a reason to quietly run on another.
    pub(super) fn model(&self, spec: Option<&str>) -> Result<Option<ModelPick>, ToolError> {
        let Some(spec) = spec else { return Ok(None) };
        match crate::agents::resolve_model(spec, &self.sender.shared.models) {
            Ok(Some(id)) => Ok(Some(ModelPick::Exact(id))),
            Ok(None) => Ok(Some(ModelPick::Session)),
            Err(why) => Err(ToolError::failed_with(
                format!("no model `{spec}`"),
                format!(
                    "Task was not run: {why}. Call it again with one of these ids exactly, \
                     or without `model`."
                ),
            )),
        }
    }

    /// Validates inputs and either looks up an existing subagent or creates and
    /// registers a new one. Checked synchronously so background calls fail fast
    /// on bad ids, unknown agents, or unknown models.
    pub(crate) fn prepare(
        &self,
        agent: Option<String>,
        model: Option<String>,
        subagent_id: Option<SubagentId>,
    ) -> Result<PreparedSubagent, ToolError> {
        let shared = &self.sender.shared;

        if let Some(id) = subagent_id {
            if agent.is_some() || model.is_some() {
                return Err(ToolError::failed_with(
                    "cannot change agent or model of an existing subagent",
                    "An existing subagent keeps its original `agent` and `model`. Call Task \
                     with `subagent_id` and `prompt` (and optionally `background`) only, or \
                     omit `subagent_id` to start a new subagent.",
                ));
            }
            let Some(handle) = shared.subagents.get(&id) else {
                let known: Vec<String> = shared
                    .subagents
                    .ids()
                    .into_iter()
                    .map(|existing| existing.0)
                    .collect();
                return Err(ToolError::failed_with(
                    format!("no subagent `{id}`"),
                    if known.is_empty() {
                        format!(
                            "No subagent `{id}` exists in this session yet. Call Task without \
                             `subagent_id` to start one."
                        )
                    } else {
                        format!(
                            "No subagent `{id}` exists in this session. Existing subagent ids: {}. \
                             Pass one of those as `subagent_id`, or omit it to start a new subagent.",
                            known.join(", ")
                        )
                    },
                ));
            };
            return Ok(PreparedSubagent {
                id,
                handle,
                fallback_notice: None,
            });
        }

        let def = self.agent(agent.as_deref())?;
        let asked = self.model(model.as_deref())?;
        let mut fallback_notice = None;
        let (model_pick, model_spec) = match (asked, def.as_ref().and_then(|d| d.model.as_deref()))
        {
            (Some(pick), _) => (pick, model),
            (None, None) => (ModelPick::Default, None),
            (None, Some(spec)) => match crate::agents::resolve_model(spec, &shared.models) {
                Ok(Some(id)) => (ModelPick::Exact(id), Some(spec.to_string())),
                Ok(None) => (ModelPick::Session, Some(spec.to_string())),
                Err(why) => {
                    fallback_notice = Some(format!(
                        "Agent `{}` asks for model `{spec}`: {why}. It runs on the default subagent model.\n",
                        def.as_ref().map_or("", |d| d.name.as_str())
                    ));
                    (ModelPick::Default, None)
                }
            },
        };

        let id = SubagentId::new();
        let session = SubagentSession::new(
            id.clone(),
            def.map(|d| d.name),
            model_pick,
            model_spec,
            Arc::new(self.sender.ws.fork()),
        );
        let handle = shared.subagents.insert(session);

        Ok(PreparedSubagent {
            id,
            handle,
            fallback_notice,
        })
    }

    /// Runs a new or existing subagent on `task` and returns its reply and id.
    pub(crate) async fn run(
        &self,
        task: String,
        agent: Option<String>,
        model: Option<String>,
        subagent_id: Option<SubagentId>,
        cancel: &CancellationToken,
    ) -> Result<SubagentReply, ToolError> {
        let prepared = self.prepare(agent, model, subagent_id)?;
        let id = prepared.id.clone();
        let report = self.execute(prepared, task, cancel).await?;
        Ok(SubagentReply {
            subagent_id: id,
            report,
        })
    }

    /// Runs a fresh-context ephemeral subagent using an inline [`AgentDef`]
    /// without persisting it into the session's named agent list (used by
    /// Yaca Verify strict mode for black-box read-only validation).
    pub(crate) async fn run_ephemeral(
        &self,
        def: &AgentDef,
        task: String,
        cancel: &CancellationToken,
    ) -> Result<String, ToolError> {
        let id = SubagentId::new();
        let mut session = SubagentSession::new(
            id.clone(),
            Some(def.name.clone()),
            ModelPick::Default,
            None,
            Arc::new(self.sender.ws.fork()),
        );
        let registry = self
            .sender
            .registry
            .delegated()
            .only(|tool| crate::agents::allows(def, tool));
        let me = Caller {
            registry: Arc::new(registry),
            ws: session.ws.clone(),
            under: Some(self.row.clone()),
            model: session.model.clone(),
            ..self.sender.clone()
        };
        me.emit(AgentEvent::SubagentMessage {
            subagent_id: id,
            call_id: self.row.clone(),
            agent: Some(def.name.clone()),
            title: self.title.clone(),
            text: task.clone(),
            at: TsMillis::now(),
        });
        session
            .history
            .push(Message::user_text(format_lead_message(&task)));
        self.run_loop(&me, &mut session, Some(def), cancel).await
    }

    /// Executes one lead-agent message inside a prepared subagent conversation.
    pub(crate) async fn execute(
        &self,
        prepared: PreparedSubagent,
        task: String,
        cancel: &CancellationToken,
    ) -> Result<String, ToolError> {
        let shared = &self.sender.shared;

        if let Some(notice) = prepared.fallback_notice {
            // Said on the row, and the work goes on: the agent's instructions
            // still apply on another model.
            self.sender.emit(AgentEvent::ToolCallProgress {
                call_id: self.row.clone(),
                chunk: notice,
            });
        }

        // Wait for any in-flight background turn of this same subagent to
        // finish so history mutations never interleave.
        let mut session = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ToolError::Cancelled),
            guard = prepared.handle.lock() => guard,
        };
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }

        let def = session
            .agent
            .as_deref()
            .and_then(|name| shared.agents.iter().find(|d| d.name == name).cloned());

        let registry = self.sender.registry.delegated();
        let registry = match &def {
            Some(def) => registry.only(|tool| crate::agents::allows(def, tool)),
            None => registry,
        };

        let me = Caller {
            registry: Arc::new(registry),
            ws: session.ws.clone(),
            under: Some(self.row.clone()),
            model: session.model.clone(),
            ..self.sender.clone()
        };

        // Emit the lead-agent message to the event stream before calling the
        // model so the side chat renders it immediately as a live chat turn.
        me.emit(AgentEvent::SubagentMessage {
            subagent_id: session.id.clone(),
            call_id: self.row.clone(),
            agent: session.agent.clone(),
            title: self.title.clone(),
            text: task.clone(),
            at: TsMillis::now(),
        });

        session.ensure_balanced_history();
        session
            .history
            .push(Message::user_text(format_lead_message(&task)));

        let outcome = self.run_loop(&me, &mut session, def.as_ref(), cancel).await;

        session.ensure_balanced_history();
        if let Some(recorder) = &shared.recorder {
            let loaded_tools = session.loaded_tools.lock().unwrap().clone();
            recorder.subagent(
                &self.turn,
                &session.id,
                session.agent.clone(),
                session.model_spec.clone(),
                loaded_tools,
                session.history.clone(),
            );
        }

        outcome
    }

    async fn run_loop(
        &self,
        me: &Caller,
        session: &mut SubagentSession,
        def: Option<&AgentDef>,
        cancel: &CancellationToken,
    ) -> Result<String, ToolError> {
        let shared = &self.sender.shared;
        // Times a `SubagentStop` hook sent this subagent back to work.
        let mut returns = 0;
        let mut spent = TokenCounts::default();
        let additional_roots = me.ws.additional_text();
        let mut cached_system: Option<(Intent, String)> = None;

        for step in 1..=MAX_STEPS + 1 {
            if cancel.is_cancelled() {
                return Err(ToolError::Cancelled);
            }

            // Read before every request, like the lead agent's: the mode the
            // human switched to and the model they picked apply from the next step.
            let state = shared.state.lock().unwrap().clone();
            let model = me.model();
            let intent = state.mode.intent();
            if let Some(reason) = shared
                .budget
                .exceeded(super::budget::is_free(model.effective_pricing()))
            {
                return Err(ToolError::failed(reason));
            }
            let system = match &cached_system {
                Some((ci, text)) if *ci == intent => text.clone(),
                _ => {
                    let mut caps = prompt::PromptCapabilities::from_registry(
                        &me.registry,
                        intent,
                        shared.sandbox,
                    );
                    if let Some(runtime) = &shared.sandbox_runtime {
                        caps.sandbox_shell =
                            Some(prompt::SandboxShellKind::from_shell(runtime.shell()));
                        caps.sandbox_network = Some(runtime.network_mode());
                    }
                    let built = prompt::build_subagent(&prompt::SubagentPrompt {
                        project_root: me.ws.root(),
                        intent,
                        shell: shared.shell,
                        caps,
                        co_author_commits: shared.co_author_commits,
                        additional_roots: &additional_roots,
                        isolation: shared.isolation.as_ref(),
                        instructions: me.instructions.as_deref(),
                        skills: me.skills.as_deref(),
                        plugin_context: me.plugin_context.as_deref(),
                        memory: me.memory.as_deref(),
                        agent: def,
                        mcp_notes: me.mcp_notes.as_deref(),
                    });
                    cached_system = Some((intent, built.clone()));
                    built
                }
            };
            let tools = me.registry.schemas(intent);
            let fp = crate::session::binding::fingerprint(&model.id, &system, &tools);
            if session.bound_to.as_ref() != Some(&fp) {
                strip_thinking(&mut session.history);
                session.bound_to = Some(fp);
            }

            if let Some((ver, note)) = shared.contract.note_if_changed(session.contract_version) {
                session.contract_version = Some(ver);
                if let Some(note) = note {
                    session.history.push(Message::user_text(note));
                }
            }

            let mut messages = shared.shown_to(&model, &session.history);
            crate::message::answer_dangling_calls(&mut messages);
            crate::message::merge_adjacent_roles(&mut messages);
            let request = ProviderRequest {
                model: model.id.clone(),
                system,
                messages,
                tools,
                max_tokens: model.max_output.min(MAX_OUTPUT_TOKENS),
                effort: model.request_effort(state.effort),
                thinking: model.supports_thinking,
            };
            let done = self.complete(me, &session.id, request, cancel).await?;
            // The subagent runs on the session's model, which may be a router:
            // the request is paid for by the model the router chose.
            let price = shared.pricing_of(done.routed.as_ref(), model.effective_pricing());
            shared
                .ledger
                .add_as(SpendKind::Subagent, done.usage, price, done.cost);
            for &(counts, price, cost) in &done.aside_usage {
                shared
                    .ledger
                    .add_as(SpendKind::Decision, counts, price, cost);
                spent.add(counts);
            }
            spent.add(done.usage);
            me.emit(AgentEvent::SubagentUsage {
                call_id: self.row.clone(),
                tokens: spent,
            });

            let said = text_of(&done.blocks);
            let spoke = !said.trim().is_empty();
            let cut_without_answer =
                done.stop_reason == crate::event::StopReason::MaxTokens
                    && done.calls.is_empty()
                    && !spoke;
            if !done.blocks.is_empty() && !cut_without_answer {
                session.history.push(Message::assistant(done.blocks));
            }
            if done.calls.is_empty() {
                if step <= MAX_STEPS {
                    if let Some(back) = shared.subagent_stop(&mut returns, cancel).await {
                        session.history.push(back);
                        continue;
                    }
                }
                return report(said);
            }
            if step > MAX_STEPS {
                return Err(ToolError::failed_with(
                    format!("subagent did not finish within {MAX_STEPS} steps"),
                    "The subagent used all its steps without writing a report. What it \
                     changed is in the working tree: look before going on. Give the \
                     rest to a subagent as a narrower task, or do it yourself.",
                ));
            }

            let mut results = me.run_batch(&self.turn, &done.calls, cancel).await;
            if step == MAX_STEPS {
                // In the same message as the results: a second user message
                // in a row is one the provider may refuse.
                results.push(ContentBlock::Text {
                    text: OUT_OF_STEPS.to_string(),
                });
            }
            session.history.push(Message::tool_results(results));
        }

        unreachable!("the last step either reports or fails")
    }

    /// One answer from the model. Text and reasoning stream as dedicated
    /// `SubagentTextDelta` / `SubagentThinkingDelta` events so the side chat
    /// shows live activity without leaking into the lead agent's main feed.
    async fn complete(
        &self,
        me: &Caller,
        subagent_id: &SubagentId,
        request: ProviderRequest,
        cancel: &CancellationToken,
    ) -> Result<Completion, ToolError> {
        let failed = |err: ProviderError| ToolError::failed(format!("subagent: {err}"));

        let opened = me.shared.open(me.provider.as_ref(), request, cancel);
        let mut stream = match opened.await {
            Ok(stream) => stream,
            Err(_) if cancel.is_cancelled() => return Err(ToolError::Cancelled),
            Err(err) => return Err(failed(err)),
        };

        let record_partial = |acc: Accumulator| {
            let partial = acc.finish();
            let price = me
                .shared
                .pricing_of(partial.routed.as_ref(), me.model().effective_pricing());
            me.shared
                .ledger
                .add_as(SpendKind::Subagent, partial.usage, price, partial.cost);
            for &(counts, p, c) in &partial.aside_usage {
                me.shared.ledger.add_as(SpendKind::Decision, counts, p, c);
            }
        };
        let mut acc = Accumulator::new(self.turn.clone());
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    record_partial(acc);
                    return Err(ToolError::Cancelled);
                }
                item = stream.next() => match item {
                    None => break,
                    Some(Ok(event)) => {
                        for out in acc.push(event) {
                            match out {
                                AgentEvent::ToolCallPreparing { .. } => {
                                    me.emit_stream(out);
                                }
                                AgentEvent::TextDelta { block_id, text, .. } => {
                                    me.emit(AgentEvent::SubagentTextDelta {
                                        subagent_id: subagent_id.clone(),
                                        call_id: self.row.clone(),
                                        block_id,
                                        text,
                                    });
                                }
                                AgentEvent::ThinkingDelta { block_id, text, .. } => {
                                    me.emit(AgentEvent::SubagentThinkingDelta {
                                        subagent_id: subagent_id.clone(),
                                        call_id: self.row.clone(),
                                        block_id,
                                        text,
                                    });
                                }
                                _ => {}
                            }
                        }
                    },
                    Some(Err(err)) => {
                        record_partial(acc);
                        return Err(failed(err));
                    }
                },
            }
        }
        Ok(acc.finish())
    }
}

fn text_of(blocks: &[ContentBlock]) -> String {
    let parts: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect();
    parts.join("\n\n")
}

fn report(mut text: String) -> Result<String, ToolError> {
    if text.is_empty() {
        return Err(ToolError::failed("subagent returned empty response"));
    }
    if text.len() > REPORT_MAX_BYTES {
        let cut = (0..=REPORT_MAX_BYTES)
            .rev()
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(0);
        text.truncate(cut);
        text.push_str(&format!(
            "\n[report truncated: showing first {REPORT_MAX_BYTES} bytes]"
        ));
    }
    Ok(text)
}
