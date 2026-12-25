//! Reusable OpenAI Responses API provider (`POST {base_url}/v1/responses`).
//!
//! Can be instantiated either with a standard bearer API key or with
//! `AuthMode::ChatGptOAuth` for ChatGPT plan-usage subscriptions. In
//! subscription mode it strips unsupported parameters, refreshes tokens once on
//! HTTP 401 (before emitting stream deltas), surfaces App Limit refusals as
//! non-retryable errors without falling back to any API key, and reports `$0.0`
//! cost so tokens remain tracked without fabricating API spend.

pub mod body;
pub mod events;

use std::path::PathBuf;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};

use super::chatgpt_oauth;
use super::http;
use super::registry::ProviderSpec;
use super::{Provider, ProviderEvent, ProviderRequest, ProviderStream};
use crate::error::ProviderError;

/// Authentication mode for [`ResponsesProvider`].
#[derive(Debug, Clone)]
pub enum AuthMode {
    ApiKey(Option<String>),
    ChatGptOAuth { config_dir: PathBuf },
}

pub struct ResponsesProvider {
    http: reqwest::Client,
    spec: ProviderSpec,
    auth: AuthMode,
}

impl ResponsesProvider {
    /// Creates a standard Open Responses provider using an optional API key.
    pub fn new(spec: ProviderSpec, key: Option<String>) -> Self {
        Self::with_auth(spec, AuthMode::ApiKey(key))
    }

    /// Creates a provider backed by a ChatGPT OAuth subscription profile.
    pub fn chatgpt_oauth(spec: ProviderSpec, config_dir: PathBuf) -> Self {
        Self::with_auth(spec, AuthMode::ChatGptOAuth { config_dir })
    }

    pub fn with_auth(spec: ProviderSpec, auth: AuthMode) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(http::STREAM_IDLE_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http, spec, auth }
    }

    fn is_subscription(&self) -> bool {
        matches!(self.auth, AuthMode::ChatGptOAuth { .. })
    }

    fn build_headers(&self, token: Option<&str>) -> Result<HeaderMap, ProviderError> {
        let mut map = HeaderMap::new();
        map.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        map.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if let Some(tok) = token.filter(|t| !t.trim().is_empty()) {
            let value = HeaderValue::from_str(&format!("Bearer {tok}"))
                .map_err(|e| ProviderError::Config(format!("invalid bearer token header: {e}")))?;
            map.insert(AUTHORIZATION, value);
        }
        Ok(map)
    }

    async fn send_once(
        &self,
        req: &ProviderRequest,
        token: Option<&str>,
    ) -> Result<reqwest::Response, ProviderError> {
        let headers = self.build_headers(token)?;
        let payload = body::build_body(req, self.is_subscription());
        self.http
            .post(self.spec.api("/responses"))
            .headers(headers)
            .json(&payload)
            .send()
            .await
            .map_err(http::network_error)
    }
}

fn format_subscription_error(err: ProviderError) -> ProviderError {
    match err {
        e if e.is_app_limit() => match e {
            ProviderError::Http {
                status,
                message,
                retry_after_s,
            } => ProviderError::Http {
                status,
                message: format!(
                    "{message} — check this app's limit in ChatGPT Settings → Usage"
                ),
                retry_after_s,
            },
            other => other,
        },
        other => other,
    }
}

#[async_trait]
impl Provider for ResponsesProvider {
    fn name(&self) -> &str {
        &self.spec.id
    }

    async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
        match &self.auth {
            AuthMode::ApiKey(key) => {
                let resp = self.send_once(&req, key.as_deref()).await?;
                let resp = http::check_status(resp, &self.spec, key.as_deref()).await?;
                Ok(http::pump(resp, events::Decoder::default()))
            }
            AuthMode::ChatGptOAuth { config_dir } => {
                let token = chatgpt_oauth::active_bearer(config_dir)
                    .await
                    .map_err(|e| ProviderError::Config(e.to_string()))?;
                let resp = self.send_once(&req, Some(&token)).await?;

                let resp = if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                    let refreshed = chatgpt_oauth::active_bearer_force_refresh(config_dir)
                        .await
                        .map_err(|e| {
                            ProviderError::Config(format!(
                                "ChatGPT session expired and refresh failed ({e}); sign in again"
                            ))
                        })?;
                    let retry_resp = self.send_once(&req, Some(&refreshed)).await?;
                    if retry_resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                        let _ = chatgpt_oauth::mark_active_signed_out(config_dir);
                        return Err(ProviderError::Http {
                            status: 401,
                            message: "ChatGPT session expired; sign in again".into(),
                            retry_after_s: None,
                        });
                    }
                    retry_resp
                } else {
                    resp
                };

                let resp = http::check_status(resp, &self.spec, Some(&token))
                    .await
                    .map_err(format_subscription_error)?;

                // Emit an explicit $0.0 cost so UsageMeter tracks tokens without
                // accruing API-rate dollars for subscription-covered requests.
                let inner = http::pump(resp, events::Decoder::default());
                let cost_prefix = futures_util::stream::once(async {
                    Ok(ProviderEvent::Cost { usd: 0.0 })
                });
                Ok(Box::pin(futures_util::StreamExt::chain(cost_prefix, inner)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ContentBlock, Message};
    use crate::provider::http::StreamDecoder;
    use crate::provider::{BlockKind, ToolSchema};
    use serde_json::json;

    fn sample_req() -> ProviderRequest {
        ProviderRequest {
            model: "gpt-5".into(),
            system: "Be concise.".into(),
            messages: vec![
                Message::user_text("Hello"),
                Message::assistant(vec![ContentBlock::ToolUse {
                    id: "call_1".into(),
                    name: "read".into(),
                    input: json!({ "path": "a.rs" }),
                    thought_signature: None,
                }]),
                Message::tool_results(vec![ContentBlock::ToolResult {
                    tool_use_id: "call_1".into(),
                    content: "fn main() {}".into(),
                    is_error: false,
                }]),
            ],
            tools: vec![ToolSchema {
                name: "read".into(),
                description: "Read a file".into(),
                input_schema: json!({ "type": "object" }),
            }],
            max_tokens: 4096,
            effort: None,
            thinking: false,
        }
    }

    #[test]
    fn subscription_body_strips_unsupported_fields() {
        let mut req = sample_req();
        req.effort = Some(crate::intent::Effort::Medium);
        let sub_body = body::build_body(&req, true);
        assert!(sub_body.get("temperature").is_none());
        assert!(sub_body.get("top_p").is_none());
        assert!(sub_body.get("max_tokens").is_none());
        assert!(sub_body.get("max_output_tokens").is_none());
        assert_eq!(sub_body["instructions"], "Be concise.");
        assert_eq!(sub_body["reasoning"]["effort"], "medium");
        assert_eq!(sub_body["tools"][0]["strict"], false);

        let api_body = body::build_body(&req, false);
        assert_eq!(api_body["max_output_tokens"], 4096);
        assert_eq!(api_body["tools"][0]["strict"], false);
    }

    #[test]
    fn decoder_parses_text_tool_call_and_usage() {
        let mut dec = events::Decoder::default();
        let evs1 = dec
            .payload(r#"{"type":"response.created","response":{"model":"gpt-5"}}"#)
            .unwrap();
        assert!(matches!(evs1[0], ProviderEvent::MessageStart { .. }));

        let evs2 = dec
            .payload(r#"{"type":"response.output_item.added","output_index":0,"item":{"id":"msg_1","type":"message"}}"#)
            .unwrap();
        assert!(matches!(evs2[0], ProviderEvent::BlockStart { index: 0, .. }));

        let evs3 = dec
            .payload(r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"delta":"Hi"}"#)
            .unwrap();
        assert!(matches!(
            &evs3[0],
            ProviderEvent::TextDelta { index: 0, text } if text == "Hi"
        ));

        let evs4 = dec
            .payload(r#"{"type":"response.output_item.added","output_index":1,"item":{"id":"fc_1","call_id":"call_1","name":"read","type":"function_call"}}"#)
            .unwrap();
        assert!(matches!(
            &evs4[0],
            ProviderEvent::BlockStart { index: 1, kind: BlockKind::ToolUse { id, name } }
                if id == "call_1" && name == "read"
        ));

        let evs5 = dec
            .payload(r#"{"type":"response.function_call_arguments.delta","item_id":"fc_1","output_index":1,"delta":"{\"path\":\"a.rs\"}"}"#)
            .unwrap();
        assert!(matches!(&evs5[0], ProviderEvent::ToolInputDelta { index: 1, .. }));

        let evs6 = dec
            .payload(r#"{"type":"response.completed","response":{"usage":{"input_tokens":120,"output_tokens":30,"input_tokens_details":{"cached_tokens":20}}}}"#)
            .unwrap();
        assert!(matches!(
            evs6[0],
            ProviderEvent::MessageDelta {
                stop_reason: Some(crate::event::StopReason::ToolUse),
                usage
            } if usage.input == 100 && usage.cache_read == 20 && usage.output == 30
        ));
        assert!(matches!(evs6[1], ProviderEvent::MessageStop));
    }

    #[test]
    fn app_limit_errors_are_not_retryable() {
        let app_limit = ProviderError::Http {
            status: 429,
            message: "app_limit_exceeded: weekly cap reached".into(),
            retry_after_s: None,
        };
        assert!(app_limit.is_app_limit());
        assert!(!app_limit.is_retryable());

        let transient = ProviderError::Http {
            status: 429,
            message: "rate limit exceeded".into(),
            retry_after_s: Some(2),
        };
        assert!(!transient.is_app_limit());
        assert!(transient.is_retryable());
    }
}
