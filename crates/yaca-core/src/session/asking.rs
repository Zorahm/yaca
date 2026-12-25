//! The question before a call (§5.7): whether to ask, asking, and counting.
//!
//! Apart from `calls` because it is a decision of its own with rules of its
//! own — standing rules before the mode, a refusal before bypass — and running
//! a call only needs its answer.

use tokio_util::sync::CancellationToken;

use crate::event::AgentEvent;
use crate::id::{CallId, RequestId};
use crate::intent::TrustMode;
use crate::permission::policy::Decision;
use crate::permission::{review, PermissionAnswer, PermissionNeed, PermissionRequest};
use crate::tool::take_description;

use super::accumulator::PendingCall;
use super::calls::Caller;

/// Position of the call within the batch, for the `2 of 3` counter (§5.7).
#[derive(Clone, Copy)]
pub(super) struct Queue<'a> {
    pub(super) asked: u32,
    pub(super) rest: &'a [PendingCall],
}

/// What happens to a call before it runs.
pub(super) enum Gate {
    Pass,
    Ask,
    /// A standing refusal covers it; the note goes to the agent.
    Refused(Option<String>),
}

pub(super) enum Answer {
    Allowed,
    /// `standing`: the human refused every call like this one, not only this
    /// one, and the model has to hear that.
    Denied {
        reason: Option<String>,
        standing: bool,
    },
    Cancelled,
}

impl Caller {
    /// Whether this call needs to ask for permission right now.
    ///
    /// Standing rules come before the mode, so a refusal holds under bypass
    /// too: bypass means "stop asking me", not "do what I said no to".
    pub(super) fn gate(&self, need: &PermissionNeed) -> Gate {
        let standing = self.shared.broker.standing(need);
        match self.shared.policy().decide(need, standing.as_ref()) {
            Decision::Pass => Gate::Pass,
            Decision::Ask => Gate::Ask,
            Decision::Refuse(reason) => Gate::Refused(reason),
        }
    }

    /// Whether the safety reviewer (Decision model, or the session's own LLM
    /// when no Decision model is configured) may answer this question in place
    /// of the human.
    ///
    /// - In Auto mode, routine non-invariant questions are reviewed automatically.
    /// - OS-level Computer Use actions are always reviewed first (even outside
    ///   Auto) so safe desktop steps do not interrupt the user on every click,
    ///   while unsafe, irreversible, or ambiguous actions still ask the human.
    /// - Invariants, unsaved deletions, and plugin `Ask` hooks always ask the human.
    pub(super) fn reviewable(&self, need: &PermissionNeed) -> bool {
        // Invariant 1 of yaca-sandbox: ZERO LLMs or Decision models in sandbox
        // security decisions.
        if self.shared.sandbox_runtime.is_some()
            && matches!(
                need.kind,
                crate::permission::PermissionKind::RunCommand
                    | crate::permission::PermissionKind::SandboxNetwork
                    | crate::permission::PermissionKind::SandboxGitPush
            )
        {
            return false;
        }
        let policy = self.shared.policy();
        let computer_use = need.kind == crate::permission::PermissionKind::ComputerUse;
        let blocked_by_contract = need.tool == "Bash"
            && self
                .shared
                .contract
                .compiled()
                .is_some_and(|c| c.has_path_walls());
        (policy.trust == TrustMode::Auto || computer_use)
            && !policy.bypass
            && need.invariant.is_none()
            && need.unsaved.is_none()
            && !blocked_by_contract
    }

    /// Asks the Decision model whether the call is safe, or the session's own
    /// model when there is no Decision model (if chat fallback is enabled).
    /// `AskHuman` means ask the human.
    pub(super) async fn review_call(
        &self,
        need: &PermissionNeed,
        cancel: &CancellationToken,
    ) -> review::ReviewVerdict {
        let decision_cfg = &self.shared.decision_config;
        let options = review::ReviewOptions {
            threshold: decision_cfg.review_threshold,
            timeout: decision_cfg.review_timeout(),
            allow_chat_fallback: decision_cfg.allow_chat_fallback,
        };
        let decision_setup = decision_cfg
            .enabled
            .then_some(self.shared.decision.as_ref())
            .flatten();
        let (provider, model, systemone, pricing) = match decision_setup {
            Some(setup) => (
                setup.provider.clone(),
                setup.model.clone(),
                setup.systemone.clone(),
                self.shared.decision_pricing.unwrap_or_default(),
            ),
            None => {
                if !options.allow_chat_fallback {
                    return review::ReviewVerdict::AskHuman;
                }
                (
                    self.provider.clone(),
                    self.model().id,
                    None,
                    self.model().effective_pricing(),
                )
            }
        };
        tokio::select! {
            _ = cancel.cancelled() => review::ReviewVerdict::AskHuman,
            verdict = review::review_with_options(
                systemone.as_deref(),
                provider.as_ref(),
                &model,
                need,
                options,
                Some((&self.shared.ledger, pricing)),
            ) => verdict,
        }
    }

    /// Shows the §5.7 block and waits. There is no timeout, only turn cancellation.
    pub(super) async fn ask(
        &self,
        call_id: &CallId,
        need: &PermissionNeed,
        cancel: &CancellationToken,
        queue: Queue<'_>,
    ) -> Answer {
        let id = RequestId::new();
        let rx = self.shared.broker.open(id.clone());

        let position = queue.asked + 1;
        self.shared.notify(
            "permission_prompt",
            format!("Yaca needs your permission: {}", need.target),
        );
        self.emit(AgentEvent::PermissionRequested {
            request: PermissionRequest {
                id: id.clone(),
                call_id: call_id.clone(),
                kind: need.kind,
                target: need.target.clone(),
                detail: need.detail.clone(),
                note: need.note.clone(),
                size_bytes: need.size_bytes,
                files: need.files,
                invariant: need.invariant,
                unsaved: need.unsaved.clone(),
                server: need.server.clone(),
                // The primary root, as `PermissionNeed::scopes` expects: rules
                // for the project are relative to it, rules for an additional
                // root are absolute, and neither reads the other.
                scopes: need.scopes(self.ws.root()),
                position,
                total: position + self.still_to_ask(&queue),
            },
        });

        let answer = tokio::select! {
            _ = cancel.cancelled() => {
                self.shared.broker.forget(&id);
                self.emit(AgentEvent::PermissionResolved { request_id: id });
                return Answer::Cancelled;
            }
            received = rx => received,
        };

        self.emit(AgentEvent::PermissionResolved { request_id: id });

        match answer {
            // The dispatcher has already issued the rule; the worker only has to skip.
            Ok(PermissionAnswer::Allow) | Ok(PermissionAnswer::AllowAlways { .. }) => {
                Answer::Allowed
            }
            Ok(PermissionAnswer::Deny { reason }) => Answer::Denied {
                reason,
                standing: false,
            },
            // The rule itself was set by the dispatcher, like a grant.
            Ok(PermissionAnswer::DenyAlways { reason, .. }) => Answer::Denied {
                reason,
                standing: true,
            },
            // The channel is closed: the question was cancelled along with the turn.
            Err(_) => Answer::Cancelled,
        }
    }

    /// How many more calls in this batch will ask for permission. It is counted
    /// again before each question: "allow always" along the way may
    /// clear part of the queue, and the `2 of 3` counter has to account for it.
    fn still_to_ask(&self, queue: &Queue<'_>) -> u32 {
        queue
            .rest
            .iter()
            .filter(|call| {
                let Some(tool) = self.registry.get(&call.name, self.intent())
                else {
                    return false;
                };
                let mut input = call.input.clone();
                if !tool.keeps_description() {
                    let _ = take_description(&mut input);
                }
                let Some(need) = tool.permission(self.ws.as_ref(), &input) else {
                    return false;
                };
                // In Auto the reviewer may answer instead of the human, and it
                // has not been asked yet: counting these would promise
                // questions that mostly never come.
                matches!(self.gate(&need), Gate::Ask) && !self.reviewable(&need)
            })
            .count() as u32
    }
}
