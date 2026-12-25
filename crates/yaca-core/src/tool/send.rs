//! File delivery is separate from reading: the model receives only a receipt.

use super::{Narration, Tool, ToolCtx, ToolOutput};
use crate::{event::AgentEvent, id::DeliveryId, intent::Intent, sent, ToolError};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_BATCH_FILES: usize = 50;

pub struct Send;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileItem {
    path: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    caption: Option<String>,
    #[serde(default = "auto")]
    display_hint: String,
}

impl FileItem {
    fn note(&self) -> Option<String> {
        self.description
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.caption.clone().filter(|s| !s.trim().is_empty()))
    }
}

fn auto() -> String {
    "auto".into()
}

fn parse_input(input: Value) -> Result<Vec<FileItem>, ToolError> {
    let obj = input
        .as_object()
        .ok_or_else(|| ToolError::failed("expected an object argument"))?;
    let has_files = obj.contains_key("files");
    let has_path = obj.contains_key("path");
    if has_files && has_path {
        return Err(ToolError::failed(
            "provide either 'files' or 'path', not both",
        ));
    }
    if has_files {
        for key in obj.keys() {
            if key != "files" {
                return Err(ToolError::failed(format!(
                    "unknown field '{key}'; expected only 'files'"
                )));
            }
        }
        let items: Vec<FileItem> = serde_json::from_value(obj["files"].clone())
            .map_err(|e| ToolError::failed(format!("invalid 'files': {e}")))?;
        if items.is_empty() {
            return Err(ToolError::failed("'files' must contain at least one file"));
        }
        if items.len() > MAX_BATCH_FILES {
            return Err(ToolError::failed(format!(
                "Send supports at most {MAX_BATCH_FILES} files per call"
            )));
        }
        return Ok(items);
    }
    if has_path {
        let item: FileItem =
            serde_json::from_value(input).map_err(|e| ToolError::failed(e.to_string()))?;
        return Ok(vec![item]);
    }
    Err(ToolError::failed("missing required 'files' array"))
}

fn input_paths(input: &Value) -> Vec<&str> {
    if let Some(arr) = input["files"].as_array() {
        return arr
            .iter()
            .filter_map(|item| item["path"].as_str())
            .collect();
    }
    if let Some(path) = input["path"].as_str() {
        return vec![path];
    }
    Vec::new()
}

#[async_trait]
impl Tool for Send {
    fn name(&self) -> &'static str {
        "Send"
    }
    fn description(&self) -> &'static str {
        "Present one or more final files (deliverables or artifacts) to the user in chat. Call this ONLY for final outputs the user asked you to create, build, export, or inspect—do NOT call it for every source file you edit during normal coding, intermediate drafts, or unchanged files you already sent. Pass related outputs together in the `files` array so they appear in one compact group. Every path is resolved relative to the workspace and verified to exist as a regular file before delivery. On desktop, Yaca provides native local actions (open in panel, open in system app, reveal in file manager, save as, copy path) and never launches executables directly. You receive only a receipt; do not repeat the file contents."
    }
    fn properties(&self) -> Value {
        json!({
            "files": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_BATCH_FILES,
                "description": "One or more final files to present together as a group.",
                "items": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Relative or absolute path to an existing regular file."},
                        "title": {"type": "string", "description": "Optional human-readable card title."},
                        "description": {"type": "string", "description": "Optional short description of the file."},
                        "display_hint": {"type": "string", "enum": ["auto", "inline", "artifact", "attachment"], "default": "auto", "description": "Optional UI preference; auto chooses by file type. Executables always stay attachments."}
                    },
                    "required": ["path"],
                    "additionalProperties": false
                }
            }
        })
    }
    fn required(&self) -> &'static [&'static str] {
        &["files"]
    }
    fn narration(&self) -> Narration {
        Narration::Interface
    }
    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }
    fn target(&self, input: &Value) -> Option<String> {
        let paths = input_paths(input);
        match paths.len() {
            0 => None,
            1 => Some(paths[0].to_owned()),
            n => Some(format!("{n} files")),
        }
    }
    fn permission(
        &self,
        ws: &crate::workspace::Workspace,
        input: &Value,
    ) -> Option<crate::permission::PermissionNeed> {
        let mut first_need: Option<crate::permission::PermissionNeed> = None;
        for raw in input_paths(input) {
            let Ok(abs) = ws.resolve_new(raw) else {
                continue;
            };
            if let Some(need) = super::files::read_need(ws, self.name(), raw, abs) {
                if need.invariant == Some(crate::permission::Invariant::SecretFile) {
                    return Some(need);
                }
                if first_need.is_none() {
                    first_need = Some(need);
                }
            }
        }
        first_need
    }
    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let items = parse_input(input)?;
        let ws = ctx.ws.clone();
        let delivered = tokio::task::spawn_blocking(move || {
            // Validate every path and hint first so a missing file or directory
            // fails the whole call cleanly instead of leaving partial cards.
            for item in &items {
                let (source, _) = sent::validate_source(&ws, &item.path)?;
                let name = source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                sent::routing(name, &item.display_hint)?;
            }
            let batch_id = if items.len() > 1 {
                Some(DeliveryId::new().to_string())
            } else {
                None
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let file = sent::deliver_with_batch(
                    &ws,
                    &item.path,
                    item.title.clone(),
                    item.note(),
                    &item.display_hint,
                    batch_id.clone(),
                )?;
                out.push(file);
            }
            Ok::<_, ToolError>(out)
        })
        .await
        .map_err(|e| ToolError::failed(e.to_string()))??;

        let text = format_receipt(&delivered);
        for file in delivered {
            ctx.events.emit(AgentEvent::FileSent { file });
        }
        Ok(ToolOutput::new(text))
    }
}

fn format_receipt(files: &[sent::SentFile]) -> String {
    if let [file] = files {
        let origin = match file.origin {
            Some(sent::FileOrigin::Temp) => ", temp",
            Some(sent::FileOrigin::External) => ", external",
            _ => "",
        };
        let exec = if file.is_executable == Some(true) {
            ", executable (not auto-launched)"
        } else {
            ""
        };
        return format!(
            "Success: File '{}' ({} bytes{}{}) is now delivered and visible to the user ({}). Do not call Send for this file again unless you modify it.",
            file.display_path.as_deref().unwrap_or(&file.name),
            file.size,
            origin,
            exec,
            match file.render_type {
                sent::RenderType::Inline => "inline",
                sent::RenderType::Artifact => "artifact",
                sent::RenderType::Attachment => "attachment",
            }
        );
    }
    let mut lines = vec![format!(
        "Success: {} files are now delivered and visible to the user:",
        files.len()
    )];
    for file in files {
        let origin = match file.origin {
            Some(sent::FileOrigin::Temp) => ", temp",
            Some(sent::FileOrigin::External) => ", external",
            _ => "",
        };
        let exec = if file.is_executable == Some(true) {
            ", executable"
        } else {
            ""
        };
        lines.push(format!(
            "- '{}' ({} bytes{}{})",
            file.display_path.as_deref().unwrap_or(&file.name),
            file.size,
            origin,
            exec
        ));
    }
    lines.push("Do not call Send for these files again unless you modify them.".into());
    lines.join("\n")
}
