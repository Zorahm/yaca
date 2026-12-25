//! Request body builder for OpenAI Responses API (`POST {base_url}/v1/responses`).
//!
//! Designed as a reusable Open Responses transport: standard API-key callers
//! keep optional sampling/output limits, while ChatGPT subscription mode
//! strips unsupported fields (`temperature`, `top_p`, `max_tokens`,
//! `max_output_tokens`) before sending.

use serde_json::{json, Map, Value};

use crate::intent::Effort;
use crate::message::{ContentBlock, Message, Role};
use crate::provider::{ProviderRequest, ToolSchema};

/// Builds a streaming Responses API JSON request body.
///
/// When `subscription_mode` is `true`, unsupported fields (`temperature`,
/// `top_p`, `max_tokens`, `max_output_tokens`) are omitted/removed.
pub fn build_body(req: &ProviderRequest, subscription_mode: bool) -> Value {
    let mut map = Map::new();
    map.insert("model".into(), json!(req.model));
    map.insert("stream".into(), json!(true));
    map.insert("store".into(), json!(false));

    if !req.system.is_empty() {
        map.insert("instructions".into(), json!(req.system));
    }

    map.insert("input".into(), wire_input(&req.messages));

    if !req.tools.is_empty() {
        map.insert("tools".into(), wire_tools(&req.tools));
    }

    if let Some(effort) = req.effort.filter(|e| *e != Effort::Auto && *e != Effort::None) {
        let mut reasoning = Map::new();
        reasoning.insert("effort".into(), json!(effort.as_api()));
        if req.thinking {
            reasoning.insert("summary".into(), json!("auto"));
        }
        map.insert("reasoning".into(), Value::Object(reasoning));
    } else if req.thinking && !subscription_mode {
        map.insert("reasoning".into(), json!({ "summary": "auto" }));
    }

    if !subscription_mode {
        map.insert("max_output_tokens".into(), json!(req.max_tokens));
    }

    let mut value = Value::Object(map);
    if subscription_mode {
        strip_unsupported_subscription_fields(&mut value);
    }
    value
}

/// Removes parameters rejected by ChatGPT plan-usage Responses API endpoints.
pub fn strip_unsupported_subscription_fields(body: &mut Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.remove("temperature");
        obj.remove("top_p");
        obj.remove("max_tokens");
        obj.remove("max_output_tokens");
    }
}

fn wire_tools(tools: &[ToolSchema]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|t| {
                // OpenAI Responses API defaults omitted `strict` to `true`, which
                // forces models to populate every optional schema property with
                // empty placeholders (`""`, `[]`, `0`). Keep non-strict mode
                // explicitly to match Chat Completions and allow optional/mutually
                // exclusive tool parameters.
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                    "strict": false,
                })
            })
            .collect(),
    )
}

fn wire_input(messages: &[Message]) -> Value {
    let mut items = Vec::new();
    for msg in messages {
        match msg.role {
            Role::User => push_user(&mut items, msg),
            Role::Assistant => push_assistant(&mut items, msg),
        }
    }
    Value::Array(items)
}

fn push_user(items: &mut Vec<Value>, msg: &Message) {
    let mut parts = Vec::new();
    for block in &msg.content {
        match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                let output = if *is_error {
                    format!("Error: {content}")
                } else {
                    content.clone()
                };
                items.push(json!({
                    "type": "function_call_output",
                    "call_id": tool_use_id,
                    "output": output,
                }));
            }
            ContentBlock::Text { text } => {
                parts.push(json!({ "type": "input_text", "text": text }));
            }
            ContentBlock::Image {
                media_type, data, ..
            } => {
                parts.push(json!({
                    "type": "input_image",
                    "image_url": format!("data:{media_type};base64,{data}"),
                }));
            }
            _ => {}
        }
    }
    if !parts.is_empty() {
        items.push(json!({
            "role": "user",
            "content": parts,
        }));
    }
}

fn push_assistant(items: &mut Vec<Value>, msg: &Message) {
    let mut text_parts = Vec::new();
    for block in &msg.content {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                text_parts.push(json!({ "type": "output_text", "text": text }));
            }
            ContentBlock::Text { .. } => {}
            ContentBlock::ToolUse {
                id, name, input, ..
            } => {
                if !text_parts.is_empty() {
                    items.push(json!({
                        "role": "assistant",
                        "content": std::mem::take(&mut text_parts),
                    }));
                }
                let arguments = serde_json::to_string(input).unwrap_or_else(|_| "{}".into());
                items.push(json!({
                    "type": "function_call",
                    "call_id": id,
                    "name": name,
                    "arguments": arguments,
                }));
            }
            _ => {}
        }
    }
    if !text_parts.is_empty() {
        items.push(json!({
            "role": "assistant",
            "content": text_parts,
        }));
    }
}
