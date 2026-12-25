//! `verify_http` — direct loopback-only HTTP probing with secret scrubbing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Method;
use serde_json::{json, Value};

use crate::error::ToolError;
use crate::intent::Intent;
use crate::runtime_verify::VerifyOrchestrator;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};

use super::ensure_loopback_url;

const MAX_BODY_CHARS: usize = 16 * 1024;

pub struct VerifyHttp {
    orch: Arc<VerifyOrchestrator>,
}

impl VerifyHttp {
    pub fn new(orch: Arc<VerifyOrchestrator>) -> Self {
        VerifyHttp { orch }
    }
}

#[async_trait]
impl Tool for VerifyHttp {
    fn name(&self) -> &str {
        "verify_http"
    }

    fn description(&self) -> &str {
        "Send a direct HTTP request to a loopback URL (localhost / 127.0.0.1 / ::1 only) during Yaca Verify."
    }

    fn properties(&self) -> Value {
        json!({
            "method": {
                "type": "string",
                "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]
            },
            "url": {
                "type": "string",
                "description": "Target loopback URL, e.g. http://127.0.0.1:3000/api/health."
            },
            "headers": {
                "type": "object",
                "additionalProperties": { "type": "string" }
            },
            "body": {
                "description": "Optional request body (string or JSON object)."
            },
            "timeout_ms": {
                "type": "integer",
                "description": "Timeout in milliseconds (default 10000)."
            }
        })
    }

    fn required(&self) -> &[&str] {
        &["method", "url"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Agent, Intent::Plan]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let method = input.get("method").and_then(|v| v.as_str())?;
        let url = input.get("url").and_then(|v| v.as_str())?;
        Some(format!("{method} {url}"))
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        ctx.check_cancelled()?;
        let method_str = input
            .get("method")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::failed("missing `method`"))?
            .to_ascii_uppercase();
        let url = input
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::failed("missing `url`"))?;

        if let Err(host) = ensure_loopback_url(url) {
            self.orch.record_egress_blocked(&host, "http").await;
            return Err(ToolError::failed(format!(
                "[BLOCKED EGRESS: {host}] verify_http only allows loopback URLs (localhost, 127.0.0.1, ::1)."
            )));
        }

        let method = Method::from_bytes(method_str.as_bytes())
            .map_err(|_| ToolError::failed(format!("unsupported HTTP method `{method_str}`")))?;
        let timeout_ms = input
            .get("timeout_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(10_000)
            .clamp(500, 60_000);

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(timeout_ms))
            .build()
            .map_err(|e| ToolError::failed(e.to_string()))?;

        let mut req = client.request(method, url);
        if let Some(headers) = input.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in headers {
                if let Some(val) = v.as_str() {
                    req = req.header(k.as_str(), val);
                }
            }
        }
        if let Some(body) = input.get("body") {
            match body {
                Value::String(s) => req = req.body(s.clone()),
                Value::Null => {}
                other => {
                    req = req
                        .header("Content-Type", "application/json")
                        .body(other.to_string());
                }
            }
        }

        let started = Instant::now();
        let resp = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => return Err(ToolError::Cancelled),
            res = req.send() => res,
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let scrubber = self.orch.scrubber().await;

        let resp = match resp {
            Ok(r) => r,
            Err(err) => {
                self.orch
                    .record_http_result(&method_str, url, None, duration_ms, true)
                    .await;
                return Err(ToolError::failed(scrubber.scrub(&err.to_string())));
            }
        };

        let status = resp.status();
        let status_code = status.as_u16();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let raw_body = resp.text().await.unwrap_or_default();
        let scrubbed_body = scrubber.scrub(&raw_body);
        let body_out = if scrubbed_body.chars().count() > MAX_BODY_CHARS {
            let cut: String = scrubbed_body.chars().take(MAX_BODY_CHARS).collect();
            format!("{cut}\n[...truncated...]")
        } else {
            scrubbed_body
        };

        self.orch
            .record_http_result(
                &method_str,
                url,
                Some(status_code),
                duration_ms,
                status_code >= 400,
            )
            .await;

        Ok(ToolOutput::new(format!(
            "HTTP {status_code} ({}) in {duration_ms}ms\nContent-Type: {content_type}\n\n{body_out}",
            status.canonical_reason().unwrap_or(""),
        )))
    }
}
