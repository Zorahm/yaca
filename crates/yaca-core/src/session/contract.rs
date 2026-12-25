//! Session contract store shared between human commands, tool checks,
//! compaction, and the end-of-turn `done_when` gate.
//!
//! State lives here in the core (`Shared::contract`) and is emitted whole as
//! [`AgentEvent::ContractUpdated`]. When the human sets, edits, or clears a
//! contract, `pending_model_note` is raised so the worker injects a concise
//! context note into the next model message without mutating the cached system
//! prompt.

use std::sync::Mutex;

use tokio_util::sync::CancellationToken;

use crate::contract::{
    format_summary, CompiledContract, ContractCheckResult, ContractCheckStatus, ContractState,
    TaskContract,
};
use crate::event::{AgentEvent, EventSink};
use crate::message::ContentBlock;
use crate::process::shell::Shell;
use crate::verify::{self, Verdict};
use crate::workspace::Workspace;

/// How many times one turn may be sent back to work by failing `done_when`
/// contract checks before escalating to the human.
pub(super) const MAX_CONTRACT_RETURNS: u32 = 3;

/// Result of running the active contract's `done_when` shell checks.
pub(super) enum GateOutcome {
    /// No active contract, no checks configured, or every check exited 0.
    Passed,
    /// At least one check failed, timed out, or could not start.
    Failed { for_model: String, for_human: String },
    /// The turn was cancelled while checks were running.
    Cancelled,
}

#[derive(Default)]
struct State {
    active: Option<CompiledContract>,
    results: Vec<ContractCheckResult>,
    pending_model_note: bool,
    version: u64,
}

pub struct ContractStore {
    events: EventSink,
    state: Mutex<State>,
}

impl ContractStore {
    pub fn new(events: EventSink) -> Self {
        ContractStore {
            events,
            state: Mutex::default(),
        }
    }

    /// Returns the compiled contract if one is active.
    pub fn compiled(&self) -> Option<CompiledContract> {
        self.state.lock().unwrap().active.clone()
    }

    /// Returns the whole current snapshot for compaction or state queries.
    pub fn snapshot(&self) -> Option<ContractState> {
        let state = self.state.lock().unwrap();
        state.active.as_ref().map(|compiled| ContractState {
            contract: compiled.contract().clone(),
            results: state.results.clone(),
        })
    }

    /// Returns the compiled contract and its current version if one is active.
    pub fn compiled_versioned(&self) -> Option<(u64, CompiledContract)> {
        let state = self.state.lock().unwrap();
        state.active.clone().map(|c| (state.version, c))
    }

    /// Returns a formatted note for a subagent if the contract version changed
    /// since `seen_version`.
    pub fn note_if_changed(&self, seen_version: Option<u64>) -> Option<(u64, Option<String>)> {
        let state = self.state.lock().unwrap();
        if seen_version == Some(state.version) {
            return None;
        }
        if seen_version.is_none() && state.active.is_none() {
            return Some((state.version, None));
        }
        let note = match &state.active {
            Some(compiled) => Some(format!(
                "[Active task contract]\n{}\nFollow this contract strictly. Do not attempt writes outside `scope` or inside `never`.",
                format_summary(compiled.contract())
            )),
            None => Some("[Task contract cleared]\nThere is no active task contract anymore.".to_string()),
        };
        Some((state.version, note))
    }

    /// Restores a recorded contract when reopening a session without raising a
    /// redundant "updated by the user" note.
    pub fn seed(&self, snapshot: Option<ContractState>) {
        let mut state = self.state.lock().unwrap();
        state.version = state.version.wrapping_add(1);
        match snapshot {
            Some(snap) => match snap.contract.compile() {
                Ok(compiled) => {
                    let mut results = if snap.results.len() == compiled.contract().checks.len() {
                        snap.results
                    } else {
                        ContractState::pending(compiled.contract().clone()).results
                    };
                    for r in &mut results {
                        if r.status == ContractCheckStatus::Running {
                            r.status = ContractCheckStatus::Pending;
                        }
                    }
                    state.active = Some(compiled);
                    state.results = results;
                    state.pending_model_note = false;
                }
                Err(_) => {
                    state.active = None;
                    state.results.clear();
                    state.pending_model_note = false;
                }
            },
            None => {
                state.active = None;
                state.results.clear();
                state.pending_model_note = false;
            }
        }
    }

    /// Sets an initial contract from `SessionConfig` (e.g. CLI `--contract`)
    /// and notifies the model on the first message.
    pub fn seed_initial(&self, contract: TaskContract) -> Result<ContractState, String> {
        let compiled = contract.compile()?;
        let snapshot = ContractState::pending(compiled.contract().clone());
        {
            let mut state = self.state.lock().unwrap();
            state.version = state.version.wrapping_add(1);
            state.active = Some(compiled);
            state.results = snapshot.results.clone();
            state.pending_model_note = true;
        }
        Ok(snapshot)
    }

    /// Applies a human `Command::SetContract` update and emits
    /// [`AgentEvent::ContractUpdated`].
    pub fn set(&self, next: Option<TaskContract>) -> Result<Option<ContractState>, String> {
        let snapshot = match next {
            None => {
                let mut state = self.state.lock().unwrap();
                if state.active.is_none() {
                    return Ok(None);
                }
                state.version = state.version.wrapping_add(1);
                state.active = None;
                state.results.clear();
                state.pending_model_note = true;
                None
            }
            Some(contract) => {
                let compiled = contract.compile()?;
                let snap = ContractState::pending(compiled.contract().clone());
                let mut state = self.state.lock().unwrap();
                let unchanged = state
                    .active
                    .as_ref()
                    .is_some_and(|cur| cur.contract() == compiled.contract());
                if unchanged {
                    return Ok(Some(ContractState {
                        contract: compiled.contract().clone(),
                        results: state.results.clone(),
                    }));
                }
                state.version = state.version.wrapping_add(1);
                state.active = Some(compiled);
                state.results = snap.results.clone();
                state.pending_model_note = true;
                Some(snap)
            }
        };
        self.events.emit(AgentEvent::ContractUpdated {
            contract: snapshot.clone(),
        });
        Ok(snapshot)
    }

    /// Marks check `index` with `result` if the contract `version` still matches.
    pub fn update_check_result(&self, version: u64, index: usize, result: ContractCheckResult) {
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if state.version != version {
                return;
            }
            let Some(contract) = state.active.as_ref().map(|a| a.contract().clone()) else {
                return;
            };
            if index >= state.results.len() {
                return;
            }
            state.results[index] = result;
            ContractState {
                contract,
                results: state.results.clone(),
            }
        };
        self.events.emit(AgentEvent::ContractUpdated {
            contract: Some(snapshot),
        });
    }

    /// Resets any `Running` check back to `Pending` when verification stops early.
    pub fn reset_running_to_pending(&self, version: u64) {
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if state.version != version {
                return;
            }
            let mut changed = false;
            for r in &mut state.results {
                if r.status == ContractCheckStatus::Running {
                    r.status = ContractCheckStatus::Pending;
                    changed = true;
                }
            }
            if !changed {
                return;
            }
            let Some(contract) = state.active.as_ref().map(|a| a.contract().clone()) else {
                return;
            };
            ContractState {
                contract,
                results: state.results.clone(),
            }
        };
        self.events.emit(AgentEvent::ContractUpdated {
            contract: Some(snapshot),
        });
    }

    /// Resets all check statuses to `Pending` before a fresh verification pass.
    pub fn reset_results(&self, version: u64) {
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if state.version != version {
                return;
            }
            let Some(contract) = state.active.as_ref().map(|a| a.contract().clone()) else {
                return;
            };
            state.results = contract
                .checks
                .iter()
                .map(|c| ContractCheckResult {
                    command: c.command.clone(),
                    status: ContractCheckStatus::Pending,
                    exit_code: None,
                    output: None,
                })
                .collect();
            ContractState {
                contract,
                results: state.results.clone(),
            }
        };
        self.events.emit(AgentEvent::ContractUpdated {
            contract: Some(snapshot),
        });
    }

    pub fn clear_pending_note(&self) {
        self.state.lock().unwrap().pending_model_note = false;
    }

    /// Produces a user-message note when the human set, updated, or cleared
    /// the contract since the model last saw it.
    pub fn take_model_note(&self) -> Option<ContentBlock> {
        let active = {
            let mut state = self.state.lock().unwrap();
            if !state.pending_model_note {
                return None;
            }
            state.pending_model_note = false;
            state.active.as_ref().map(|c| c.contract().clone())
        };
        let text = match active {
            Some(contract) => format!(
                "[Task contract set by the user]\n{}\nFollow this contract strictly. Do not attempt writes outside `scope` or inside `never`.",
                format_summary(&contract)
            ),
            None => "[Task contract cleared by the user]\nThere is no active task contract anymore."
                .to_string(),
        };
        Some(ContentBlock::Text { text })
    }
}

/// Runs all `done_when` checks on the active contract sequentially, updating
/// [`ContractStore`] with live `Running` / terminal states as each check runs.
pub(super) async fn run_checks(
    store: &ContractStore,
    ws: &Workspace,
    shell: Shell,
    cancel: &CancellationToken,
) -> GateOutcome {
    let Some((version, compiled)) = store.compiled_versioned() else {
        return GateOutcome::Passed;
    };
    let checks = &compiled.contract().checks;
    if checks.is_empty() {
        return GateOutcome::Passed;
    }

    store.reset_results(version);
    let total = checks.len();
    let mut failures: Vec<(String, String)> = Vec::new();

    for (idx, check) in checks.iter().enumerate() {
        if cancel.is_cancelled() {
            store.reset_running_to_pending(version);
            return GateOutcome::Cancelled;
        }
        if store
            .compiled_versioned()
            .is_none_or(|(current, _)| current != version)
        {
            return GateOutcome::Passed;
        }
        store.update_check_result(
            version,
            idx,
            ContractCheckResult {
                command: check.command.clone(),
                status: ContractCheckStatus::Running,
                exit_code: None,
                output: None,
            },
        );
        let verdict = verify::run(&check.to_verify_settings(), ws, shell, cancel).await;
        match verdict {
            Verdict::Stopped => {
                store.reset_running_to_pending(version);
                return GateOutcome::Cancelled;
            }
            Verdict::Passed => {
                store.update_check_result(
                    version,
                    idx,
                    ContractCheckResult {
                        command: check.command.clone(),
                        status: ContractCheckStatus::Passed,
                        exit_code: Some(0),
                        output: None,
                    },
                );
            }
            Verdict::Failed { code, output } => {
                let how = match code {
                    Some(c) => format!("exited with code {c}"),
                    None => "terminated by signal".to_string(),
                };
                let detail = if output.trim().is_empty() {
                    how.clone()
                } else {
                    format!("{how}:\n{output}")
                };
                store.update_check_result(
                    version,
                    idx,
                    ContractCheckResult {
                        command: check.command.clone(),
                        status: ContractCheckStatus::Failed,
                        exit_code: code,
                        output: (!output.trim().is_empty()).then_some(output),
                    },
                );
                failures.push((check.command.clone(), detail));
            }
            Verdict::TimedOut { secs, output } => {
                let detail = if output.trim().is_empty() {
                    format!("timed out after {secs}s")
                } else {
                    format!("timed out after {secs}s:\n{output}")
                };
                store.update_check_result(
                    version,
                    idx,
                    ContractCheckResult {
                        command: check.command.clone(),
                        status: ContractCheckStatus::TimedOut,
                        exit_code: None,
                        output: Some(detail.clone()),
                    },
                );
                failures.push((check.command.clone(), detail));
            }
            Verdict::Broken(why) => {
                let detail = format!("failed to start: {why}");
                store.update_check_result(
                    version,
                    idx,
                    ContractCheckResult {
                        command: check.command.clone(),
                        status: ContractCheckStatus::Broken,
                        exit_code: None,
                        output: Some(why),
                    },
                );
                failures.push((check.command.clone(), detail));
            }
        }
    }

    if failures.is_empty() {
        return GateOutcome::Passed;
    }

    let failed_count = failures.len();
    let failed_cmds: Vec<&str> = failures.iter().map(|(cmd, _)| cmd.as_str()).collect();
    let mut for_model = format!(
        "[Contract done_when gate] Your turn cannot finish yet because {failed_count} of {total} required checks did not pass:"
    );
    for (cmd, detail) in &failures {
        for_model.push_str(&format!("\n\n- `{cmd}` {detail}"));
    }
    for_model.push_str(
        "\n\nFix the failures within the active contract's `scope`/`never` limits and verify again.",
    );

    let for_human = format!(
        "Contract done_when checks failed after {MAX_CONTRACT_RETURNS} attempts: {}.",
        failed_cmds.join(", ")
    );
    GateOutcome::Failed {
        for_model,
        for_human,
    }
}

