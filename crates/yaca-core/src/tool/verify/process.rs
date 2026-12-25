//! `verify_process` — manage the target app lifecycle and read scrubbed logs.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::ToolError;
use crate::intent::Intent;
use crate::runtime_verify::VerifyOrchestrator;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};

pub struct VerifyProcess {
    orch: Arc<VerifyOrchestrator>,
}

impl VerifyProcess {
    pub fn new(orch: Arc<VerifyOrchestrator>) -> Self {
        VerifyProcess { orch }
    }
}

#[async_trait]
impl Tool for VerifyProcess {
    fn name(&self) -> &str {
        "verify_process"
    }

    fn description(&self) -> &str {
        "Manage the target application process during Yaca Verify (start, restart, stop, status, logs)."
    }

    fn properties(&self) -> Value {
        json!({
            "action": {
                "type": "string",
                "enum": ["start", "restart", "stop", "status", "logs"],
                "description": "Lifecycle action to perform."
            },
            "command": {
                "type": "string",
                "description": "Optional start command override."
            },
            "url": {
                "type": "string",
                "description": "Optional healthcheck or attach URL."
            },
            "tail_lines": {
                "type": "integer",
                "description": "Number of recent log lines to return for `logs` (default 100)."
            }
        })
    }

    fn required(&self) -> &[&str] {
        &["action"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Agent, Intent::Plan]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let action = input.get("action").and_then(|v| v.as_str())?;
        let url = input.get("url").and_then(|v| v.as_str());
        Some(match url {
            Some(u) => format!("{action} {u}"),
            None => action.to_string(),
        })
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        ctx.check_cancelled()?;
        let action = input
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::failed("missing `action`"))?;
        let command = input.get("command").and_then(|v| v.as_str());
        let url = input.get("url").and_then(|v| v.as_str());

        let text = match action {
            "start" => {
                let st = self
                    .orch
                    .process_start(command, url, &ctx.cancel)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                format_status("started", &st)
            }
            "restart" => {
                let st = self
                    .orch
                    .process_restart(command, url, &ctx.cancel)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                format_status("restarted", &st)
            }
            "stop" => {
                self.orch
                    .process_stop()
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                "Process stopped.".into()
            }
            "status" => {
                let st = self
                    .orch
                    .process_status()
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                format_status("status", &st)
            }
            "logs" => {
                let tail = input
                    .get("tail_lines")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100)
                    .clamp(1, 500) as usize;
                let lines = self
                    .orch
                    .process_logs(tail)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                if lines.is_empty() {
                    "(no process logs yet)".into()
                } else {
                    lines.join("\n")
                }
            }
            other => return Err(ToolError::failed(format!("unknown action `{other}`"))),
        };
        Ok(ToolOutput::new(text))
    }
}

fn format_status(verb: &str, st: &crate::runtime_verify::process_runner::ProcessStatus) -> String {
    let mut parts = vec![format!("Process {verb}: running={}", st.running)];
    if st.attached_existing {
        parts.push("attached=true".into());
    }
    if let Some(pid) = st.pid {
        parts.push(format!("pid={pid}"));
    }
    if let Some(url) = &st.url {
        parts.push(format!("url={url}"));
    }
    if let Some(code) = st.exit_code {
        parts.push(format!("last_exit_code={code}"));
    }
    parts.join(", ")
}
