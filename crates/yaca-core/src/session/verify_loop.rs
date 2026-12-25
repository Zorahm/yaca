//! Verify-mode turn helpers: opening context, round evaluation, strict-mode
//! black-box verifier subagent, and guaranteed teardown.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::agents::{AgentDef, AgentScope};
use crate::event::{AgentEvent, TsMillis};
use crate::id::{CallId, TurnId};
use crate::runtime_verify::{RoundVerdict, VerifyStatus};

use super::subagent::Subagents;
use super::turn::Worker;

const STRICT_VERIFIER_TOOLS: &[&str] = &[
    "Read",
    "Glob",
    "Grep",
    "verify_process",
    "verify_browser",
    "verify_http",
    "verify_exec",
];

impl Worker {
    /// Activates Verify mode, prepares the opening message with git diff and
    /// config status, and returns `(opening_text, strict)`.
    pub(super) async fn start_verify_session(
        &mut self,
        user_prompt: Option<String>,
        strict_flag: bool,
        cancel: &CancellationToken,
    ) -> Result<(String, bool), String> {
        let (session_id, cfg, existed, audit) = self
            .shared
            .verify
            .begin_session(strict_flag, cancel)
            .await
            .map_err(|e| e.to_string())?;

        self.shared.verify_active.store(true, Ordering::Release);
        self.mcp_seen = None;
        self.request_head = None;

        let snap = self.shared.verify.status_snapshot();
        self.emit(AgentEvent::VerifyStatusChanged {
            active: true,
            session_id: Some(session_id.clone()),
            round: snap.round,
            max_rounds: snap.max_rounds,
            strict: snap.strict,
        });

        let diff_stat = git_diff_stat(self.ws.root()).await;
        let mut msg = format!(
            "[Yaca Verify session `{session_id}` — Round 1/{}]\n",
            cfg.verify.max_rounds
        );
        if existed {
            msg.push_str(".yaca/verify.toml was loaded.\n");
        } else {
            msg.push_str(
                ".yaca/verify.toml was not found. Inspect the project first to determine \
                 start command, URL, readiness pattern, and routes (you may create .yaca/verify.toml).\n",
            );
        }
        if let Some(url) = &cfg.verify.url {
            msg.push_str(&format!("Target URL: {url}\n"));
        }
        if !audit.shadowed_keys.is_empty() {
            msg.push_str(&format!(
                "Security: shadowed {} sensitive .env key(s) and enabled secret scrubbing.\n",
                audit.shadowed_keys.len()
            ));
        }
        if !diff_stat.is_empty() {
            msg.push_str(&format!("Current git diff summary:\n{diff_stat}\n"));
        }
        if let Some(extra) = user_prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nUser verification focus:\n{extra}\n"));
        } else {
            msg.push_str(
                "\nStart the app if needed, verify runtime behavior (HTTP/CLI/browser UI), \
                 fix any defects found, and conclude once all deterministic checks pass.\n",
            );
        }

        Ok((msg, snap.strict))
    }

    /// Runs a fresh-context, read-only black-box Verifier subagent that has no
    /// file-writing or raw shell tools.
    pub(super) async fn run_strict_verifier(
        &self,
        turn_id: &TurnId,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let search_cache = Arc::new(crate::tool::web_search::TurnSearchCache::default());
        let caller = self.caller_for_verify(search_cache);
        let row = CallId::new();
        let subagents = Subagents::new(
            caller,
            turn_id.clone(),
            row.clone(),
            Some("Strict Verifier".into()),
        );
        let def = AgentDef {
            name: "verify-strict".into(),
            description: "Fresh-context black-box runtime verifier.".into(),
            tools: Some(STRICT_VERIFIER_TOOLS.iter().map(|s| (*s).to_string()).collect()),
            model: None,
            prompt: "You are an independent black-box verifier. You cannot edit files. \
                     Test the running application strictly through verify_browser, verify_http, \
                     verify_exec, and read-only file inspection. End your report with either \
                     `VERDICT: PASS` or `VERDICT: FAIL: <concise reason>`."
                .into(),
            scope: AgentScope::User,
            path: self.ws.root().to_path_buf(),
        };

        let diff_stat = git_diff_stat(self.ws.root()).await;
        let url_hint = self
            .shared
            .verify
            .active_work_url()
            .unwrap_or_else(|| "(see .yaca/verify.toml)".into());
        let prompt = format!(
            "Validate the running app at {url_hint}.\n\
             Recent changes:\n{diff_stat}\n\
             Check the main flow, run verify_browser audit if web UI exists, check logs for errors, \
             and conclude with `VERDICT: PASS` or `VERDICT: FAIL: <reason>`."
        );

        self.emit(AgentEvent::ToolCallStarted {
            turn_id: turn_id.clone(),
            call_id: row.clone(),
            tool: "Task".into(),
            description: Some("Strict black-box verification".into()),
            target: Some(url_hint),
            input: serde_json::json!({ "agent": "verify-strict" }),
            parent: None,
        });

        let res = subagents.run_ephemeral(&def, prompt, cancel).await;
        match res {
            Ok(report) => {
                self.emit(AgentEvent::ToolCallFinished {
                    call_id: row,
                    meta: crate::event::ToolMeta {
                        lines: report.lines().count() as u32,
                        ..Default::default()
                    },
                });
                if report.contains("VERDICT: FAIL") {
                    Err(report)
                } else {
                    Ok(())
                }
            }
            Err(err) => {
                self.emit(AgentEvent::ToolCallFailed {
                    call_id: row,
                    message: err.to_string(),
                });
                Err(err.to_string())
            }
        }
    }

    /// Evaluates the current Verify round, updating `VerifyStatusChanged` when
    /// advancing to a new round.
    pub(super) async fn check_verify_round(
        &self,
        strict_failed_msg: Option<String>,
    ) -> RoundVerdict {
        let verdict = self.shared.verify.evaluate_round(strict_failed_msg).await;
        if let RoundVerdict::NextRound { round, max_rounds, .. } = &verdict {
            let snap = self.shared.verify.status_snapshot();
            self.emit(AgentEvent::VerifyStatusChanged {
                active: true,
                session_id: snap.session_id,
                round: *round,
                max_rounds: *max_rounds,
                strict: snap.strict,
            });
        }
        verdict
    }

    /// Phase 6 guaranteed teardown, called unconditionally before exiting a
    /// verify turn.
    pub(super) async fn finish_verify_session(&mut self, status: VerifyStatus) {
        self.shared.verify_active.store(false, Ordering::Release);
        self.mcp_seen = None;
        self.request_head = None;
        if let Some(report) = self.shared.verify.finish_and_teardown(status).await {
            self.emit(AgentEvent::VerifyReportReady { report });
        }
        self.emit(AgentEvent::VerifyStatusChanged {
            active: false,
            session_id: None,
            round: 0,
            max_rounds: 0,
            strict: false,
        });
        let _ = TsMillis::now();
    }
}

async fn git_diff_stat(root: &Path) -> String {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(["--no-optional-locks", "diff", "--stat"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::process::shell::CREATE_NO_WINDOW);
    match tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        _ => String::new(),
    }
}
