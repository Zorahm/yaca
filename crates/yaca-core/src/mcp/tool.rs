//! A server's tool as a tool of the session.
//!
//! The model sees it under `mcp__<server>__<tool>`: the prefix keeps a server
//! from taking the name of a built-in tool, and the server's name keeps two
//! servers from taking each other's.

use std::path::Path;

use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};

use super::hub::Mcp;
use super::protocol::{CallResult, Content, RemoteTool, ResourceContents};
use super::McpError;
use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::{PermissionKind, PermissionNeed};
use crate::picture::{self, Picture};
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};
use crate::workspace::Workspace;

pub const PREFIX: &str = "mcp__";

/// What providers accept as a tool name.
const NAME_MAX_CHARS: usize = 64;

/// How much of a server's own description of a tool reaches the model. It is
/// part of the cached head of every request.
const DESCRIPTION_MAX_CHARS: usize = 2_000;

/// How much of a result reaches the model. A server can return a whole
/// database table, and the window is the session's, not the server's.
pub(crate) const RESULT_MAX_BYTES: usize = 100_000;

/// The name the model calls a server's tool by.
pub(crate) fn name_for(server: &str, tool: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let name = format!("{PREFIX}{}__{}", clean(server), clean(tool));
    name.chars().take(NAME_MAX_CHARS).collect()
}

pub(crate) struct McpTool {
    hub: Mcp,
    server: String,
    /// The tool's name on its server.
    remote: String,
    name: String,
    description: String,
    schema: Value,
    read_only: bool,
    /// Whether this tool belongs to a `cua-driver` desktop control server.
    computer_use: bool,
    /// The server's schema has a `description` argument of its own, so the
    /// caption field of §5.4.1 cannot be added beside it.
    own_description: bool,
}

impl McpTool {
    pub(crate) fn new(
        hub: Mcp,
        server: &str,
        name: String,
        remote: &RemoteTool,
        computer_use: bool,
    ) -> Self {
        let schema = normalized(&remote.input_schema);
        let own_description = schema["properties"].get("description").is_some();
        let description = match remote.description.as_deref().map(str::trim) {
            Some(text) if !text.is_empty() => text.chars().take(DESCRIPTION_MAX_CHARS).collect(),
            _ => format!("The `{}` tool of the MCP server `{server}`.", remote.name),
        };
        let read_only = if computer_use {
            crate::computer::cua::is_read_only_tool(&remote.name, remote.read_only_hint())
        } else {
            remote.read_only()
        };
        McpTool {
            hub,
            server: server.to_string(),
            remote: remote.name.clone(),
            name,
            description,
            schema,
            read_only,
            computer_use,
            own_description,
        }
    }
}

/// A server's schema in the shape the registry builds on: an object with
/// `properties`, and without the keys providers stumble over.
fn normalized(schema: &Value) -> Value {
    let mut schema = match schema {
        Value::Object(_) => schema.clone(),
        _ => json!({}),
    };
    // Checked to be an object just above.
    if let Some(object) = schema.as_object_mut() {
        object.insert("type".into(), json!("object"));
        if !object.get("properties").is_some_and(Value::is_object) {
            object.insert("properties".into(), json!({}));
        }
        // A dialect marker means nothing to a model, and OpenAI-compatible
        // servers refuse a schema that carries one.
        object.remove("$schema");
    }
    schema
}

#[async_trait]
impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn properties(&self) -> Value {
        self.schema["properties"].clone()
    }

    fn required(&self) -> &[&str] {
        &[]
    }

    fn input_schema(&self) -> Option<Value> {
        Some(self.schema.clone())
    }

    /// §5.4.1 puts MCP calls with the actions only the model can caption.
    fn narration(&self) -> Narration {
        if self.own_description {
            Narration::Interface
        } else {
            Narration::Model
        }
    }

    fn keeps_description(&self) -> bool {
        self.own_description
    }

    /// Both for ordinary MCP tools (§8 gives "writing through MCP" a cell in
    /// the Plan column). Mutating `cua-driver` desktop actions are restricted
    /// to Agent mode, matching native `ComputerAct` and `ComputerWindow`.
    fn intents(&self) -> &'static [Intent] {
        if self.computer_use && !self.read_only {
            &[Intent::Agent]
        } else {
            &[Intent::Plan, Intent::Agent]
        }
    }

    fn concurrent(&self) -> bool {
        self.read_only && !self.computer_use
    }

    fn target(&self, _input: &Value) -> Option<String> {
        Some(format!("{} · {}", self.server, self.remote))
    }

    fn permission(&self, _ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        if self.computer_use {
            let arguments = serde_json::to_string_pretty(input).unwrap_or_default();
            let detail = if arguments.is_empty() || arguments == "{}" {
                format!("{}: {}", self.server, self.remote)
            } else {
                format!("{}: {}\n{}", self.server, self.remote, arguments)
            };
            return Some(
                PermissionNeed::new(PermissionKind::ComputerUse, &self.name, &self.remote)
                    .detail(detail)
                    .server(&self.server),
            );
        }
        if self.read_only {
            return None;
        }
        let arguments = serde_json::to_string_pretty(input).unwrap_or_default();
        Some(
            PermissionNeed::new(PermissionKind::McpWrite, &self.name, &self.remote)
                .detail(arguments)
                .server(&self.server),
        )
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let failed = |err: McpError| match err {
            McpError::Cancelled => ToolError::Cancelled,
            other => ToolError::failed(format!("{}: {other}", self.server)),
        };
        let (client, deadline) = self.hub.client(&self.server).map_err(failed)?;
        let result = match client
            .call_tool(&self.remote, input, deadline, &ctx.cancel)
            .await
        {
            Ok(result) => result,
            Err(McpError::Cancelled) if self.computer_use => {
                // Drop our client handle before reconnecting so `Stdio::drop` kills
                // any blocking OS action immediately instead of leaving `cua-driver`
                // mutating the desktop after an emergency stop.
                drop(client);
                self.hub.reconnect(&self.server);
                return Err(ToolError::Cancelled);
            }
            Err(err) => return Err(failed(err)),
        };
        let server = self.server.clone();
        let vision = ctx.vision;
        let home = ctx.ws.home().to_path_buf();
        let computer_use = self.computer_use;
        tokio::task::spawn_blocking(move || output(&server, result, vision, &home, computer_use))
            .await
            .map_err(|err| ToolError::failed(format!("{}: {err}", self.server)))?
    }
}

/// A call's result as the session's tools return theirs.
///
/// `home` is the project, where the images are kept for the feed.
fn output(
    server: &str,
    result: CallResult,
    vision: bool,
    home: &Path,
    computer_use: bool,
) -> Result<ToolOutput, ToolError> {
    let mut text = String::new();
    let mut pictures: Vec<Picture> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut add = |part: &str| {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(part);
    };

    for block in &result.content {
        match block {
            Content::Text { text } => add(text),
            Content::Image { data } => match decode_picture(data) {
                Ok((picture, bytes)) => {
                    // The human sees what the server returned, whether or
                    // not the model can.
                    let stashed = keep(home, &bytes, computer_use);
                    if let Some(rel) = &stashed {
                        if computer_use {
                            add(&format!("screenshot_path: {rel}"));
                        }
                        kept.push(rel.clone());
                    }
                    if vision {
                        if computer_use {
                            if let Some((ow, oh)) = picture.scaled_from {
                                add(&format!(
                                    "image_size: {}x{} (scaled from {}x{}; scale coordinates from {}x{} to {}x{} if passing pixels)",
                                    picture.width,
                                    picture.height,
                                    ow,
                                    oh,
                                    picture.width,
                                    picture.height,
                                    ow,
                                    oh
                                ));
                            }
                        }
                        add(&format!("[image {} — shown below]", pictures.len() + 1));
                        pictures.push(picture);
                    } else {
                        add("[image: this model cannot be shown images]");
                    }
                }
                Err(why) => add(&format!("[image that could not be read: {why}]")),
            },
            Content::Audio {} => add("[audio: not passed on]"),
            Content::Resource { resource } => add(&resource_text(resource)),
            Content::ResourceLink { uri, name } => match name {
                Some(name) => add(&format!("[resource {name}: {uri}]")),
                None => add(&format!("[resource: {uri}]")),
            },
            Content::Unknown => add("[content of a kind this client does not know]"),
        }
    }
    // Structured output alone: older clients are owed a text copy by the
    // protocol, but a server that skipped it still said something.
    if text.is_empty() {
        if let Some(structured) = &result.structured_content {
            text = serde_json::to_string_pretty(structured).unwrap_or_default();
        }
    }

    let (text, truncated) = capped(text, RESULT_MAX_BYTES);
    if result.is_error {
        let detail = if text.is_empty() {
            "The server gave no details.".to_string()
        } else {
            text
        };
        return Err(ToolError::failed_with(
            format!("{server}: the tool returned an error"),
            detail,
        ));
    }

    let mut out = ToolOutput::new(text).truncated(truncated);
    out.meta.pictures = kept;
    for (index, picture) in pictures.into_iter().enumerate() {
        out = out.picture(format!("image {}", index + 1), picture);
    }
    Ok(out)
}

/// The image for the model, and the bytes as the server sent them.
fn decode_picture(data: &str) -> Result<(Picture, Vec<u8>), String> {
    let trimmed = data.trim();
    let payload = trimmed
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .map_or(trimmed, |(_, b64)| b64.trim());
    // Reject oversized base64 strings before allocating the decoded image buffer.
    let max_b64 = (picture::MAX_FILE_BYTES as usize / 3 + 1) * 4;
    if payload.len() > max_b64 {
        return Err(picture::PictureError::TooLarge.to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|e| e.to_string())?;
    let picture = picture::prepare_bytes(&bytes).map_err(|e| e.to_string())?;
    Ok((picture, bytes))
}

/// Keeps an image of a result as a file of the project, at full size, and
/// says where, relative to the project. A file that cannot be written costs
/// the human the preview and the model nothing.
fn keep(home: &Path, bytes: &[u8], computer_use: bool) -> Option<String> {
    let stashed = if computer_use {
        picture::stash_cu(home, bytes)
    } else {
        picture::stash(home, bytes)
    };
    match stashed {
        Ok(path) => {
            let shown = path.strip_prefix(home).unwrap_or(&path);
            Some(shown.to_string_lossy().replace('\\', "/"))
        }
        Err(err) => {
            tracing::warn!(%err, "an MCP image was not kept for the feed");
            None
        }
    }
}

/// An embedded resource as text: its own, or a line saying what it is.
pub(crate) fn resource_text(resource: &ResourceContents) -> String {
    match (&resource.text, &resource.blob) {
        (Some(text), _) => text.clone(),
        (None, Some(blob)) => format!(
            "[binary resource {} ({}), {} bytes of base64 — not passed on]",
            resource.uri,
            resource.mime_type.as_deref().unwrap_or("unknown type"),
            blob.len()
        ),
        (None, None) => format!("[empty resource {}]", resource.uri),
    }
}

/// Cuts `text` to `max` bytes on a character boundary and says so in it.
pub(crate) fn capped(mut text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let total = text.len();
    let cut = (0..=max)
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    text.truncate(cut);
    text.push_str(&format!(
        "\n[truncated: the first {cut} of {total} bytes are shown. Ask the server for less at a time.]"
    ));
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(value: Value) -> CallResult {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_name_is_made_of_what_providers_accept() {
        assert_eq!(name_for("files", "read"), "mcp__files__read");
        assert_eq!(
            name_for("my server", "do.it/now"),
            "mcp__my_server__do_it_now"
        );
        assert_eq!(name_for("s", &"x".repeat(100)).chars().count(), 64);
    }

    #[test]
    fn a_schema_is_brought_to_the_shape_the_registry_builds_on() {
        let schema = normalized(&json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "properties": { "q": { "type": "string" } },
            "required": ["q"]
        }));
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["q"]));
        assert!(schema.get("$schema").is_none());
        // A server that sent no schema at all still gets a callable tool.
        assert_eq!(
            normalized(&Value::Null),
            json!({ "type": "object", "properties": {} })
        );
    }

    #[test]
    fn text_blocks_are_joined_and_links_are_named() {
        let out = output(
            "files",
            result(json!({ "content": [
                { "type": "text", "text": "one" },
                { "type": "text", "text": "two" },
                { "type": "resource_link", "uri": "file:///a.txt", "name": "a.txt" }
            ] })),
            true,
            Path::new("."),
            false,
        )
        .unwrap();
        assert_eq!(out.text, "one\ntwo\n[resource a.txt: file:///a.txt]");
        assert!(!out.meta.truncated);
    }

    #[test]
    fn structured_output_without_text_is_still_an_answer() {
        let out = output(
            "s",
            result(json!({ "structuredContent": { "n": 1 } })),
            true,
            Path::new("."),
            false,
        )
        .unwrap();
        assert!(out.text.contains("\"n\": 1"));
    }

    #[test]
    fn an_error_result_is_a_failed_call_with_the_servers_words() {
        let err = output(
            "tracker",
            result(
                json!({ "isError": true, "content": [{ "type": "text", "text": "no such task" }] }),
            ),
            true,
            Path::new("."),
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("tracker"));
        assert!(err.for_model().contains("no such task"));
    }

    #[test]
    fn a_result_over_the_limit_is_cut_and_says_so() {
        let (text, cut) = capped("я".repeat(100), 51);
        assert!(cut);
        // Cut on a character boundary, so the two-byte letters stay whole.
        assert!(text.starts_with(&"я".repeat(25)));
        assert!(text.contains("truncated"));
        assert_eq!(capped("short".into(), 51), ("short".to_string(), false));
    }

    #[test]
    fn a_broken_image_is_named_rather_than_dropped() {
        let out = output(
            "s",
            result(json!({ "content": [{ "type": "image", "data": "not base64!", "mimeType": "image/png" }] })),
            true,
            Path::new("."),
            false,
        )
        .unwrap();
        assert!(out.text.contains("could not be read"));
        assert!(out.pictures.is_empty());
        assert!(out.meta.pictures.is_empty());
    }

    #[test]
    fn cua_driver_images_support_data_uri_and_stash_in_cu_folder() {
        let dir = crate::testutil::TempDir::new();
        let png = crate::picture::tests::png(16, 16);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let data_uri = format!("data:image/png;base64,{b64}");

        let out = output(
            "cua-driver",
            result(json!({ "content": [{ "type": "image", "data": data_uri, "mimeType": "image/png" }] })),
            true,
            dir.path(),
            true,
        )
        .unwrap();
        assert_eq!(out.pictures.len(), 1);
        assert_eq!(out.meta.pictures.len(), 1);
        assert!(
            out.meta.pictures[0].starts_with(".yaca/cu/"),
            "got {}",
            out.meta.pictures[0]
        );
        assert!(
            out.text.contains("screenshot_path: .yaca/cu/"),
            "got {}",
            out.text
        );

        // Vision off still stashes screenshot_path for the feed/Read tool.
        let blind = output(
            "cua-driver",
            result(json!({ "content": [{ "type": "image", "data": b64, "mimeType": "image/png" }] })),
            false,
            dir.path(),
            true,
        )
        .unwrap();
        assert!(blind.pictures.is_empty());
        assert_eq!(blind.meta.pictures.len(), 1);
        assert!(blind.text.contains("screenshot_path: .yaca/cu/"));
    }

    #[test]
    fn cua_driver_scaled_screenshot_reports_original_dimensions_for_coordinates() {
        let dir = crate::testutil::TempDir::new();
        let big = crate::picture::tests::png(1920, 1080);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&big);

        let out = output(
            "cua-driver",
            result(json!({ "content": [{ "type": "image", "data": b64, "mimeType": "image/png" }] })),
            true,
            dir.path(),
            true,
        )
        .unwrap();
        assert_eq!(out.pictures.len(), 1);
        assert_eq!(out.pictures[0].1.scaled_from, Some((1920, 1080)));
        assert!(
            out.text.contains("scaled from 1920x1080"),
            "expected coordinate scaling notice, got: {}",
            out.text
        );
    }

    #[test]
    fn intents_and_concurrency_handle_all_four_mcp_and_cua_combinations() {
        let dir = crate::testutil::TempDir::new();
        let hub = Mcp::start(
            vec![],
            dir.path(),
            dir.path(),
            vec![dir.path().to_path_buf()],
            crate::event::EventSink::new(tokio::sync::broadcast::channel(4).0),
            None,
            true,
            crate::mcp::oauth::TokenStore::Dir(dir.path().join("tokens")),
        );
        let mk = |name: &str, read_only_hint: Option<bool>, computer_use: bool| {
            let remote = RemoteTool {
                name: name.into(),
                description: None,
                input_schema: json!({ "type": "object", "properties": {} }),
                annotations: read_only_hint.map(|hint| super::super::protocol::Annotations {
                    read_only_hint: Some(hint),
                }),
            };
            McpTool::new(
                hub.clone(),
                if computer_use { "cua-driver" } else { "github" },
                name.into(),
                &remote,
                computer_use,
            )
        };

        let ordinary_ro = mk("list", Some(true), false);
        assert_eq!(ordinary_ro.intents(), &[Intent::Plan, Intent::Agent]);
        assert!(ordinary_ro.concurrent());

        let ordinary_rw = mk("create_issue", Some(false), false);
        assert_eq!(ordinary_rw.intents(), &[Intent::Plan, Intent::Agent]);
        assert!(!ordinary_rw.concurrent());

        let cua_ro = mk("get_window_state", None, true);
        assert_eq!(cua_ro.intents(), &[Intent::Plan, Intent::Agent]);
        assert!(!cua_ro.concurrent());

        let cua_rw = mk("click", Some(false), true);
        assert_eq!(cua_rw.intents(), &[Intent::Agent]);
        assert!(!cua_rw.concurrent());
    }
}
