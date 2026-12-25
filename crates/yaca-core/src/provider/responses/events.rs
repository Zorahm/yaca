//! SSE stream decoder for OpenAI Responses API (`POST /v1/responses`).
//!
//! Translates Responses API streaming events (`response.created`,
//! `response.output_item.added`, `response.output_text.delta`,
//! `response.reasoning_summary_text.delta`, `response.function_call_arguments.delta`,
//! `response.output_item.done`, `response.completed`, `response.incomplete`,
//! `response.failed`, `error`) into normalized [`ProviderEvent`] values.

use std::collections::HashMap;

use serde_json::Value;

use crate::error::ProviderError;
use crate::event::StopReason;
use crate::provider::http::StreamDecoder;
use crate::provider::{BlockKind, ProviderEvent};
use crate::usage::TokenCounts;

#[derive(Default)]
pub struct Decoder {
    next_index: u32,
    item_indexes: HashMap<String, u32>,
    started: bool,
    saw_tool_call: bool,
    finished: bool,
    usage: TokenCounts,
}

impl Decoder {
    fn index_for(&mut self, item_id: Option<&str>, output_index: Option<u64>) -> u32 {
        let key = item_id
            .map(str::to_owned)
            .or_else(|| output_index.map(|i| format!("out:{i}")))
            .unwrap_or_else(|| format!("anon:{}", self.next_index));
        if let Some(&idx) = self.item_indexes.get(&key) {
            return idx;
        }
        let idx = self.next_index;
        self.next_index += 1;
        self.item_indexes.insert(key, idx);
        idx
    }

    fn ensure_started(&mut self, model: &str, out: &mut Vec<ProviderEvent>) {
        if !self.started {
            self.started = true;
            out.push(ProviderEvent::MessageStart {
                model: model.to_string(),
                usage: TokenCounts::default(),
            });
        }
    }
}

fn parse_usage(value: &Value) -> TokenCounts {
    let usage = value.get("usage").unwrap_or(value);
    let input_total = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let output = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let cached = usage
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let input = input_total.saturating_sub(cached);
    TokenCounts {
        input,
        output,
        cache_write: 0,
        cache_read: cached,
    }
}

fn extract_error(value: &Value) -> (u16, String) {
    let err = value
        .get("response")
        .and_then(|r| r.get("error"))
        .or_else(|| value.get("error"))
        .unwrap_or(value);
    let code = err.get("code").and_then(Value::as_str).unwrap_or("");
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Responses API error");
    let status = match code {
        "app_limit_exceeded" | "usage_limit_reached" | "rate_limit_exceeded" => 429,
        "insufficient_quota" => 402,
        "unauthorized" | "invalid_api_key" => 401,
        _ => 400,
    };
    let text = if code.is_empty() {
        message.to_string()
    } else {
        format!("{code}: {message}")
    };
    (status, text)
}

impl StreamDecoder for Decoder {
    fn payload(&mut self, payload: &str) -> Result<Vec<ProviderEvent>, ProviderError> {
        if payload == "[DONE]" {
            return Ok(self.finish());
        }
        let value: Value = serde_json::from_str(payload)
            .map_err(|e| ProviderError::Protocol(format!("invalid Responses SSE JSON: {e}")))?;

        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut out = Vec::new();

        match event_type {
            "response.created" => {
                let model = value
                    .get("response")
                    .and_then(|r| r.get("model"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.ensure_started(model, &mut out);
            }
            "response.output_item.added" => {
                self.ensure_started("", &mut out);
                if let Some(item) = value.get("item") {
                    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                    let item_id = item.get("id").and_then(Value::as_str);
                    let output_index = value.get("output_index").and_then(Value::as_u64);
                    let idx = self.index_for(item_id, output_index);
                    match item_type {
                        "message" => {
                            out.push(ProviderEvent::BlockStart {
                                index: idx,
                                kind: BlockKind::Text,
                            });
                        }
                        "reasoning" => {
                            out.push(ProviderEvent::BlockStart {
                                index: idx,
                                kind: BlockKind::Thinking,
                            });
                        }
                        "function_call" => {
                            self.saw_tool_call = true;
                            let id = item
                                .get("call_id")
                                .or_else(|| item.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            out.push(ProviderEvent::BlockStart {
                                index: idx,
                                kind: BlockKind::ToolUse { id, name },
                            });
                        }
                        _ => {}
                    }
                }
            }
            "response.output_text.delta" => {
                self.ensure_started("", &mut out);
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    let idx = self.index_for(
                        value.get("item_id").and_then(Value::as_str),
                        value.get("output_index").and_then(Value::as_u64),
                    );
                    out.push(ProviderEvent::TextDelta {
                        index: idx,
                        text: text.to_string(),
                    });
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                self.ensure_started("", &mut out);
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    let idx = self.index_for(
                        value.get("item_id").and_then(Value::as_str),
                        value.get("output_index").and_then(Value::as_u64),
                    );
                    out.push(ProviderEvent::ThinkingDelta {
                        index: idx,
                        text: text.to_string(),
                    });
                }
            }
            "response.function_call_arguments.delta" => {
                self.ensure_started("", &mut out);
                if let Some(partial) = value.get("delta").and_then(Value::as_str) {
                    let idx = self.index_for(
                        value.get("item_id").and_then(Value::as_str),
                        value.get("output_index").and_then(Value::as_u64),
                    );
                    out.push(ProviderEvent::ToolInputDelta {
                        index: idx,
                        partial_json: partial.to_string(),
                    });
                }
            }
            "response.output_item.done" => {
                if let Some(item) = value.get("item") {
                    let item_id = item.get("id").and_then(Value::as_str);
                    let output_index = value.get("output_index").and_then(Value::as_u64);
                    let idx = self.index_for(item_id, output_index);
                    out.push(ProviderEvent::BlockStop { index: idx });
                }
            }
            "response.completed" | "response.incomplete" => {
                if let Some(response) = value.get("response") {
                    self.usage.merge(parse_usage(response));
                }
                let stop_reason = if self.saw_tool_call {
                    Some(StopReason::ToolUse)
                } else if event_type == "response.incomplete" {
                    Some(StopReason::MaxTokens)
                } else {
                    Some(StopReason::EndTurn)
                };
                self.finished = true;
                out.push(ProviderEvent::MessageDelta {
                    stop_reason,
                    usage: self.usage,
                });
                out.push(ProviderEvent::MessageStop);
            }
            "response.failed" | "error" => {
                let (status, message) = extract_error(&value);
                return Err(ProviderError::Http {
                    status,
                    message,
                    retry_after_s: None,
                });
            }
            _ => {}
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ProviderEvent> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        vec![
            ProviderEvent::MessageDelta {
                stop_reason: Some(if self.saw_tool_call {
                    StopReason::ToolUse
                } else {
                    StopReason::EndTurn
                }),
                usage: self.usage,
            },
            ProviderEvent::MessageStop,
        ]
    }

    fn cut_off(&self) -> bool {
        self.started && !self.finished
    }
}
