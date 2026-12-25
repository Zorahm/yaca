//! Parsing of the Chat Completions stream into normalized `ProviderEvent`s.
//!
//! There is more state here than in the Messages API, and not by whim:
//!
//! * The shape gives no block indexes at all — this parser assigns them, and
//!   `ProviderEvent` requires monotonicity.
//! * Block boundaries do not come either. A block opens on the first delta
//!   of its kind and closes when a different kind starts or the stream
//!   ends.
//! * Reasoning is called `reasoning_content` by DeepSeek and Qwen, but
//!   `reasoning` by OpenRouter. Both are read: it is one and the same field, whose name
//!   nobody agreed on.
//! * `finish_reason` arrives before `usage`, so the end of the message
//!   is appended at the end of the stream, not on it.
//! * Gateways such as OpenRouter and DeepSeek send the full set of fields, filling
//!   what is absent with an explicit `null`. `serde(default)` covers only a missing
//!   field, not `null` — structs and vectors need their own workaround.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

use crate::error::ProviderError;
use crate::event::StopReason;
use crate::provider::http::StreamDecoder;
use crate::provider::{BlockKind, ProviderEvent};
use crate::usage::TokenCounts;

/// The chunk with which the stream announces its end.
const DONE: &str = "[DONE]";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Open {
    Text,
    Thinking,
}

#[derive(Default)]
pub(super) struct Decoder {
    started: bool,
    finished: bool,
    /// A `finish_reason` arrived, whatever it said. Without it and without
    /// `[DONE]` the connection was cut mid-answer.
    reason_seen: bool,
    /// The open text or reasoning block and its index.
    open: Option<(Open, u32)>,
    /// Index of a call in the chunk → index of our block. The shape numbers calls
    /// with its own count, which starts from zero next to the text.
    calls: BTreeMap<u32, u32>,
    next_index: u32,
    stop: Option<StopReason>,
    usage: TokenCounts,
    cost: Option<f64>,
    inference_provider: Option<String>,
}

impl StreamDecoder for Decoder {
    fn payload(&mut self, payload: &str) -> Result<Vec<ProviderEvent>, ProviderError> {
        if payload.trim() == DONE {
            return Ok(self.finish());
        }

        let chunk: Chunk = serde_json::from_str(payload)
            .map_err(|e| ProviderError::Protocol(format!("{e}: {payload}")))?;

        if let Some(error) = chunk.error {
            return Err(ProviderError::Protocol(error.message));
        }

        let mut out = Vec::new();

        if self.inference_provider.is_none() {
            if let Some(provider) = chunk
                .provider
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.inference_provider = Some(provider.to_string());
            }
        }

        if !self.started {
            self.started = true;
            out.push(ProviderEvent::MessageStart {
                model: chunk.model.clone().unwrap_or_default(),
                usage: TokenCounts::default(),
            });
        }

        // Counters arrive in a separate chunk, already without `choices`.
        if let Some(usage) = chunk.usage {
            if let Some(cost) = usage.cost.filter(|v| v.is_finite() && *v >= 0.0) {
                self.cost = Some(cost);
            }
            self.usage.merge(usage.into());
        }

        for choice in chunk.choices {
            if let Some(text) = choice.delta.reasoning() {
                out.extend(self.open_block(Open::Thinking));
                let index = self.open.expect("the block was just opened").1;
                out.push(ProviderEvent::ThinkingDelta { index, text });
            }

            if let Some(text) = choice.delta.content.filter(|t| !t.is_empty()) {
                out.extend(self.open_block(Open::Text));
                let index = self.open.expect("the block was just opened").1;
                out.push(ProviderEvent::TextDelta { index, text });
            }

            for call in choice.delta.tool_calls {
                out.extend(self.tool_call(call));
            }

            if let Some(reason) = choice.finish_reason.as_deref() {
                self.reason_seen = true;
                self.stop = parse_stop_reason(reason);
            }
        }

        Ok(out)
    }

    fn cut_off(&self) -> bool {
        !self.finished && !self.reason_seen
    }

    /// The bytes have run out. Some gateways simply close the connection without
    /// sending `[DONE]` — the tail is appended in that case too, as long as the
    /// stream said why it stopped (`cut_off`).
    fn finish(&mut self) -> Vec<ProviderEvent> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;

        let mut out = self.close_open();
        for (_, index) in std::mem::take(&mut self.calls) {
            out.push(ProviderEvent::BlockStop { index });
        }
        out.push(ProviderEvent::MessageDelta {
            stop_reason: self.stop,
            usage: self.usage,
        });
        if let Some(usd) = self.cost {
            out.push(ProviderEvent::Cost { usd });
        }
        if let Some(provider) = self.inference_provider.take() {
            out.push(ProviderEvent::InferenceProvider { provider });
        }
        out.push(ProviderEvent::MessageStop);
        out
    }
}

impl Decoder {
    /// Opens a block of the needed kind, closing the previous one if it is of another kind.
    fn open_block(&mut self, kind: Open) -> Vec<ProviderEvent> {
        if self.open.map(|(k, _)| k) == Some(kind) {
            return Vec::new();
        }

        let mut out = self.close_open();
        let index = self.take_index();
        self.open = Some((kind, index));
        out.push(ProviderEvent::BlockStart {
            index,
            kind: match kind {
                Open::Text => BlockKind::Text,
                Open::Thinking => BlockKind::Thinking,
            },
        });
        out
    }

    fn close_open(&mut self) -> Vec<ProviderEvent> {
        match self.open.take() {
            Some((_, index)) => vec![ProviderEvent::BlockStop { index }],
            None => Vec::new(),
        }
    }

    fn tool_call(&mut self, call: WireToolCall) -> Vec<ProviderEvent> {
        let mut out = Vec::new();

        let index = match self.calls.get(&call.index) {
            Some(index) => *index,
            None => {
                // The first delta of a call carries the name and the id; after that
                // only arguments arrive.
                out.extend(self.close_open());
                let index = self.take_index();
                self.calls.insert(call.index, index);
                out.push(ProviderEvent::BlockStart {
                    index,
                    kind: BlockKind::ToolUse {
                        id: call.id.unwrap_or_else(|| format!("call_{index}")),
                        name: call.function.name.unwrap_or_default(),
                    },
                });
                index
            }
        };

        if let Some(WireExtraContent {
            google:
                Some(WireGoogleExtra {
                    thought_signature: Some(signature),
                }),
        }) = call.extra_content
        {
            if !signature.is_empty() {
                out.push(ProviderEvent::SignatureDelta { index, signature });
            }
        }

        if let Some(arguments) = call.function.arguments.filter(|a| !a.is_empty()) {
            out.push(ProviderEvent::ToolInputDelta {
                index,
                partial_json: arguments,
            });
        }
        out
    }

    fn take_index(&mut self) -> u32 {
        let index = self.next_index;
        self.next_index += 1;
        index
    }
}

fn parse_stop_reason(s: &str) -> Option<StopReason> {
    Some(match s {
        "stop" => StopReason::EndTurn,
        "length" => StopReason::MaxTokens,
        "tool_calls" | "function_call" => StopReason::ToolUse,
        "content_filter" => StopReason::Refusal,
        _ => return None,
    })
}

/// An explicit `null` where, sensibly, the field is simply absent: gateways fill
/// both vectors and nested structs with nulls. Read as an `Option`, so that
/// a `null` and a missing field both become `Default`.
fn null_as_default<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Deserialize)]
struct Chunk {
    #[serde(default)]
    model: Option<String>,
    /// Actual upstream inference provider returned by OpenRouter.
    #[serde(default)]
    provider: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    choices: Vec<WireChoice>,
    #[serde(default)]
    usage: Option<WireUsage>,
    /// Some gateways put the error straight into the stream instead of a status.
    #[serde(default)]
    error: Option<WireError>,
}

#[derive(Debug, Deserialize)]
struct WireChoice {
    #[serde(default, deserialize_with = "null_as_default")]
    delta: WireDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WireDelta {
    #[serde(default)]
    content: Option<String>,
    /// DeepSeek, Qwen and compatible ones.
    #[serde(default)]
    reasoning_content: Option<String>,
    /// OpenRouter and compatible ones.
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    tool_calls: Vec<WireToolCall>,
}

impl WireDelta {
    /// One field under two names; an empty string is not a delta.
    fn reasoning(&self) -> Option<String> {
        self.reasoning_content
            .clone()
            .or_else(|| self.reasoning.clone())
            .filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Deserialize)]
struct WireToolCall {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    function: WireFunction,
    /// Vendor-specific extension fields carried on tool call deltas.
    #[serde(default)]
    extra_content: Option<WireExtraContent>,
}

#[derive(Debug, Default, Deserialize)]
struct WireExtraContent {
    #[serde(default)]
    google: Option<WireGoogleExtra>,
}

#[derive(Debug, Default, Deserialize)]
struct WireGoogleExtra {
    #[serde(default)]
    thought_signature: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WireFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireError {
    #[serde(default)]
    message: String,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsage {
    #[serde(default)]
    cost: Option<f64>,
    #[serde(default, deserialize_with = "null_as_default")]
    prompt_tokens: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    completion_tokens: u32,
    #[serde(default)]
    prompt_tokens_details: Option<WirePromptDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct WirePromptDetails {
    #[serde(default, deserialize_with = "null_as_default")]
    cached_tokens: u32,
}

impl From<WireUsage> for TokenCounts {
    fn from(u: WireUsage) -> Self {
        let cache_read = u
            .prompt_tokens_details
            .map(|d| d.cached_tokens)
            .unwrap_or(0);
        TokenCounts {
            // `prompt_tokens` also counts what was read from the cache: subtract it, otherwise
            // the input is counted twice and the money of §7.1 is overstated.
            input: u.prompt_tokens.saturating_sub(cache_read),
            output: u.completion_tokens,
            // This shape does not report cache writes at all.
            cache_write: 0,
            cache_read,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(decoder: &mut Decoder, payload: &str) -> Vec<ProviderEvent> {
        decoder.payload(payload).unwrap()
    }

    #[test]
    fn text_opens_and_closes_one_block() {
        let mut d = Decoder::default();
        let first = decode(
            &mut d,
            r#"{"model":"gpt-oss","choices":[{"delta":{"content":"hel"}}]}"#,
        );
        assert_eq!(
            first,
            vec![
                ProviderEvent::MessageStart {
                    model: "gpt-oss".into(),
                    usage: TokenCounts::default()
                },
                ProviderEvent::BlockStart {
                    index: 0,
                    kind: BlockKind::Text
                },
                ProviderEvent::TextDelta {
                    index: 0,
                    text: "hel".into()
                },
            ]
        );

        let second = decode(&mut d, r#"{"choices":[{"delta":{"content":"lo"}}]}"#);
        assert_eq!(
            second,
            vec![ProviderEvent::TextDelta {
                index: 0,
                text: "lo".into()
            }]
        );
    }

    #[test]
    fn reasoning_is_read_under_both_names() {
        let mut d = Decoder::default();
        decode(
            &mut d,
            r#"{"choices":[{"delta":{"reasoning_content":"aha"}}]}"#,
        );
        let events = decode(&mut d, r#"{"choices":[{"delta":{"reasoning":"uh-huh"}}]}"#);
        assert_eq!(
            events,
            vec![ProviderEvent::ThinkingDelta {
                index: 0,
                text: "uh-huh".into()
            }]
        );
    }

    #[test]
    fn reasoning_and_text_are_separate_blocks() {
        let mut d = Decoder::default();
        decode(&mut d, r#"{"choices":[{"delta":{"reasoning":"I think"}}]}"#);
        let events = decode(&mut d, r#"{"choices":[{"delta":{"content":"answer"}}]}"#);
        assert_eq!(
            events,
            vec![
                ProviderEvent::BlockStop { index: 0 },
                ProviderEvent::BlockStart {
                    index: 1,
                    kind: BlockKind::Text
                },
                ProviderEvent::TextDelta {
                    index: 1,
                    text: "answer".into()
                },
            ]
        );
    }

    #[test]
    fn a_tool_call_is_assembled_from_deltas() {
        let mut d = Decoder::default();
        decode(&mut d, r#"{"choices":[{"delta":{"content":"now"}}]}"#);
        let start = decode(
            &mut d,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1",
               "function":{"name":"Read","arguments":"{\"pa"}}]}}]}"#,
        );
        assert_eq!(
            start,
            vec![
                ProviderEvent::BlockStop { index: 0 },
                ProviderEvent::BlockStart {
                    index: 1,
                    kind: BlockKind::ToolUse {
                        id: "call_1".into(),
                        name: "Read".into()
                    }
                },
                ProviderEvent::ToolInputDelta {
                    index: 1,
                    partial_json: "{\"pa".into()
                },
            ]
        );

        let more = decode(
            &mut d,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,
               "function":{"arguments":"th\":\"a\"}"}}]}}]}"#,
        );
        assert_eq!(
            more,
            vec![ProviderEvent::ToolInputDelta {
                index: 1,
                partial_json: "th\":\"a\"}".into()
            }]
        );
    }

    #[test]
    fn a_tool_call_keeps_thought_signature_across_chunks() {
        let mut d = Decoder::default();
        let start = decode(
            &mut d,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_g1",
               "function":{"name":"Read","arguments":"{\"pa"},
               "extra_content":{"google":{"thought_signature":"sig-abc"}}}]}}]}"#,
        );
        assert!(start.contains(&ProviderEvent::SignatureDelta {
            index: 0,
            signature: "sig-abc".into(),
        }));

        // A follow-up chunk without `extra_content` must not emit an empty signature.
        let more = decode(
            &mut d,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,
               "function":{"arguments":"th\":\"a\"}"}}]}}]}"#,
        );
        assert!(!more
            .iter()
            .any(|ev| matches!(ev, ProviderEvent::SignatureDelta { .. })));
    }

    #[test]
    fn two_calls_get_different_blocks() {
        let mut d = Decoder::default();
        decode(
            &mut d,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a",
               "function":{"name":"Glob"}},{"index":1,"id":"b",
               "function":{"name":"Grep"}}]}}]}"#,
        );
        assert_eq!(d.calls.get(&0), Some(&0));
        assert_eq!(d.calls.get(&1), Some(&1));
    }

    #[test]
    fn reports_provider_cost_without_losing_token_counts() {
        let mut d = Decoder::default();
        decode(
            &mut d,
            r#"{"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":7,"cost":0.0023}}"#,
        );
        let tail = decode(&mut d, "[DONE]");
        assert!(tail.contains(&ProviderEvent::Cost { usd: 0.0023 }));
        assert!(tail.iter().any(|e| matches!(e, ProviderEvent::MessageDelta { usage, .. } if usage.input == 100 && usage.output == 7)));
    }

    #[test]
    fn the_end_of_the_stream_closes_blocks_and_the_message() {
        let mut d = Decoder::default();
        decode(&mut d, r#"{"choices":[{"delta":{"content":"answer"}}]}"#);
        decode(
            &mut d,
            r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        );
        decode(
            &mut d,
            r#"{"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":7,
               "prompt_tokens_details":{"cached_tokens":40}}}"#,
        );

        let tail = decode(&mut d, "[DONE]");
        assert_eq!(
            tail,
            vec![
                ProviderEvent::BlockStop { index: 0 },
                ProviderEvent::MessageDelta {
                    stop_reason: Some(StopReason::ToolUse),
                    usage: TokenCounts {
                        input: 60,
                        output: 7,
                        cache_write: 0,
                        cache_read: 40,
                    },
                },
                ProviderEvent::MessageStop,
            ]
        );

        // A stream that cut off after `[DONE]` does not append the tail a second time.
        assert_eq!(d.finish(), vec![]);
    }

    #[test]
    fn a_stream_without_done_still_closes() {
        let mut d = Decoder::default();
        decode(&mut d, r#"{"choices":[{"delta":{"content":"answer"}}]}"#);
        let tail = d.finish();
        assert_eq!(tail.last(), Some(&ProviderEvent::MessageStop));
    }

    #[test]
    fn a_stream_with_no_reason_for_stopping_is_cut_off() {
        let mut d = Decoder::default();
        decode(
            &mut d,
            r#"{"choices":[{"delta":{"reasoning_content":"hm"}}]}"#,
        );
        assert!(d.cut_off());

        decode(
            &mut d,
            r#"{"choices":[{"delta":{},"finish_reason":"eos"}]}"#,
        );
        assert!(!d.cut_off(), "an unknown reason is still a reason");
    }

    #[test]
    fn a_stream_that_said_done_is_not_cut_off() {
        let mut d = Decoder::default();
        decode(&mut d, r#"{"choices":[{"delta":{"content":"a"}}]}"#);
        decode(&mut d, "[DONE]");
        assert!(!d.cut_off());
    }

    #[test]
    fn an_error_in_the_stream_becomes_an_error() {
        let mut d = Decoder::default();
        let err = d
            .payload(r#"{"error":{"message":"overloaded"}}"#)
            .unwrap_err();
        assert!(matches!(err, ProviderError::Protocol(m) if m == "overloaded"));
    }

    #[test]
    fn an_unknown_field_does_not_break_the_stream() {
        let mut d = Decoder::default();
        assert!(d
            .payload(r#"{"choices":[{"delta":{"refusal":null}}],"whatever":1}"#)
            .is_ok());
    }

    #[test]
    fn explicit_nulls_in_place_of_structs_and_vectors_do_not_break_parsing() {
        let mut d = Decoder::default();
        // Gateways fill in with nulls everything missing from the chunk: both fields and
        // whole structs with vectors.
        assert!(d.payload(r#"{"choices":null}"#).is_ok());
        assert!(d
            .payload(r#"{"choices":[{"delta":null,"finish_reason":null}]}"#)
            .is_ok());
        assert!(d
            .payload(
                r#"{"choices":[{"delta":{"tool_calls":null,
                   "content":"answer"}}]}"#
            )
            .is_ok());
    }

    #[test]
    fn an_openrouter_chunk_with_explicit_nulls_is_parsed() {
        // Real bytes from a gateway: the full set of fields, filled with explicit
        // nulls — including `tool_calls` and the empty `prompt_tokens_details`.
        let mut d = Decoder::default();
        let events = decode(
            &mut d,
            r#"{"id":"router-d6d029170e66d258051ba7ea8c2098de","object":"chat.completion.chunk","created":1788115438,"model":"deepseek-v4-flash","choices":[{"index":0,"finish_reason":null,"logprobs":null,"delta":{"role":null,"content":"Hi","reasoning_content":null,"tool_calls":null}}],"usage":{"prompt_tokens":2858,"completion_tokens":29,"total_tokens":2887,"prompt_tokens_details":{}}}"#,
        );
        assert_eq!(
            events,
            vec![
                ProviderEvent::MessageStart {
                    model: "deepseek-v4-flash".into(),
                    usage: TokenCounts::default()
                },
                ProviderEvent::BlockStart {
                    index: 0,
                    kind: BlockKind::Text
                },
                ProviderEvent::TextDelta {
                    index: 0,
                    text: "Hi".into()
                },
            ]
        );

        // Counters from the same chunk reach the end of the message; the cache in
        // empty details is zero.
        let tail = d.finish();
        assert!(matches!(
            tail.as_slice(),
            [
                ProviderEvent::BlockStop { index: 0 },
                ProviderEvent::MessageDelta {
                    usage: TokenCounts {
                        input: 2858,
                        output: 29,
                        cache_write: 0,
                        cache_read: 0
                    },
                    ..
                },
                ProviderEvent::MessageStop,
            ]
        ));
    }

    #[test]
    fn explicit_nulls_in_usage_and_later_costless_chunk_preserve_state() {
        let mut d = Decoder::default();
        decode(
            &mut d,
            r#"{"choices":[{"delta":{"content":"hi"}}],"usage":{"cost":0.12,"prompt_tokens":10,"completion_tokens":null,"prompt_tokens_details":{"cached_tokens":null}}}"#,
        );
        decode(
            &mut d,
            r#"{"choices":[],"usage":{"prompt_tokens":null,"completion_tokens":5}}"#,
        );
        let tail = d.finish();
        assert!(matches!(
            tail.as_slice(),
            [
                ProviderEvent::BlockStop { index: 0 },
                ProviderEvent::MessageDelta {
                    usage: TokenCounts {
                        input: 10,
                        output: 5,
                        cache_write: 0,
                        cache_read: 0,
                    },
                    ..
                },
                ProviderEvent::Cost { usd },
                ProviderEvent::MessageStop,
            ] if (*usd - 0.12).abs() < f64::EPSILON
        ));
    }
}
