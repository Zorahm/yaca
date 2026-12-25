//! `verify_exec` — bounded CLI verification inside the sanitized Verify env.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::secrets::command_touches_secret;
use crate::runtime_verify::VerifyOrchestrator;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};

pub struct VerifyExec {
    orch: Arc<VerifyOrchestrator>,
}

impl VerifyExec {
    pub fn new(orch: Arc<VerifyOrchestrator>) -> Self {
        VerifyExec { orch }
    }
}

#[async_trait]
impl Tool for VerifyExec {
    fn name(&self) -> &str {
        "verify_exec"
    }

    fn description(&self) -> &str {
        "Run a bounded CLI verification command inside Yaca Verify's sanitized environment and egress proxy."
    }

    fn properties(&self) -> Value {
        json!({
            "command": {
                "type": "string",
                "description": "Shell command to execute inside the sanitized verify environment."
            },
            "timeout_sec": {
                "type": "integer",
                "description": "Timeout in seconds (default 30)."
            }
        })
    }

    fn required(&self) -> &[&str] {
        &["command"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Agent]
    }

    fn target(&self, input: &Value) -> Option<String> {
        input.get("command").and_then(|v| v.as_str()).map(str::to_string)
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        ctx.check_cancelled()?;
        let command = input
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::failed("missing `command`"))?;
        if command_touches_secret(command, ctx.ws.root()) {
            return Err(ToolError::failed(
                "verify_exec cannot access secret or .env files directly",
            ));
        }
        let timeout_sec = input
            .get("timeout_sec")
            .and_then(|v| v.as_u64())
            .unwrap_or(30)
            .clamp(1, 300);

        let (code, output) = self
            .orch
            .run_exec(command, timeout_sec, &ctx.cancel)
            .await
            .map_err(|e| ToolError::failed(e.to_string()))?;

        let summary = format!(
            "Exit code: {}\n{}",
            code.map_or("signal".into(), |c| c.to_string()),
            if output.is_empty() {
                "(no output)"
            } else {
                &output
            }
        );
        if code == Some(0) {
            Ok(ToolOutput::new(summary))
        } else {
            Err(ToolError::failed(summary))
        }
    }
}
