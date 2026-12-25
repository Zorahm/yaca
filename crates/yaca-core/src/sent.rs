//! Durable file deliveries. Journals carry metadata, never file bodies.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use crate::id::DeliveryId;
use crate::{ToolError, Workspace};

const MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// File extensions treated as executable/script payloads that must never be
/// launched directly via OS file associations.
pub const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "msi", "bat", "cmd", "ps1", "vbs", "scr", "com", "pif", "sh", "appimage", "command",
    "dmg", "pkg",
];

/// Executable extensions that are plain text scripts safe to inspect as code
/// inside the side panel without executing them.
pub const TEXT_SCRIPT_EXTENSIONS: &[&str] = &["ps1", "sh", "bat", "cmd"];

/// Where a presented file lives relative to the session workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileOrigin {
    Workspace,
    Temp,
    External,
}

/// Returns whether `ext` (with or without a leading dot) is on the executable blocklist.
pub fn is_executable_ext(ext: &str) -> bool {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    EXECUTABLE_EXTENSIONS.contains(&clean.as_str())
}

/// Returns whether `path` carries an executable extension from [`EXECUTABLE_EXTENSIONS`].
pub fn is_executable_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(is_executable_ext)
}

/// Returns whether `ext` (with or without a leading dot) is a text script extension.
pub fn is_text_script_ext(ext: &str) -> bool {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    TEXT_SCRIPT_EXTENSIONS.contains(&clean.as_str())
}

/// Strips Windows verbatim prefixes (`\\?\` / `\\?\UNC\`) while keeping native separators.
pub fn canonical_plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        text.into_owned()
    }
}

/// Extracts modification time as Unix milliseconds when available.
pub fn mtime_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn known_temp_dirs() -> Vec<PathBuf> {
    let mut raw = vec![std::env::temp_dir()];
    for var in ["TEMP", "TMP", "TMPDIR"] {
        if let Some(val) = std::env::var_os(var) {
            if !val.is_empty() {
                raw.push(PathBuf::from(val));
            }
        }
    }
    #[cfg(unix)]
    {
        raw.push(PathBuf::from("/tmp"));
        raw.push(PathBuf::from("/var/tmp"));
    }
    let mut dirs = Vec::new();
    for candidate in raw {
        let resolved = fs::canonicalize(&candidate).unwrap_or(candidate);
        if !dirs.contains(&resolved) {
            dirs.push(resolved);
        }
    }
    dirs
}

fn comparable_dir_prefix(path: &Path) -> String {
    let mut text = crate::workspace::roots::plain(path);
    #[cfg(windows)]
    {
        text = text.to_ascii_lowercase();
    }
    if !text.ends_with('/') {
        text.push('/');
    }
    text
}

fn comparable_file_path(path: &Path) -> String {
    let text = crate::workspace::roots::plain(path);
    #[cfg(windows)]
    {
        text.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

fn classify_origin_with_temps(ws: &Workspace, canonical: &Path, temp_dirs: &[PathBuf]) -> FileOrigin {
    let form = ws.in_form(canonical);
    if ws.contains(&form) {
        return FileOrigin::Workspace;
    }
    let file_key = comparable_file_path(canonical);
    if temp_dirs
        .iter()
        .any(|dir| file_key.starts_with(&comparable_dir_prefix(dir)))
    {
        return FileOrigin::Temp;
    }
    FileOrigin::External
}

/// Classifies a canonicalized file path relative to `ws` and system temp directories.
pub fn classify_origin(ws: &Workspace, canonical: &Path) -> FileOrigin {
    classify_origin_with_temps(ws, canonical, &known_temp_dirs())
}

fn display_path_for(ws: &Workspace, canonical: &Path, origin: FileOrigin) -> String {
    match origin {
        FileOrigin::Workspace => ws.display(canonical),
        FileOrigin::Temp | FileOrigin::External => crate::workspace::roots::plain(canonical),
    }
}

/// Delivery readers reopen this root without the session's worktree mapping.
pub fn root(ws: &Workspace) -> &Path {
    ws.home()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RenderType {
    Inline,
    Artifact,
    Attachment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SentFile {
    pub id: DeliveryId,
    pub name: String,
    pub title: String,
    pub caption: Option<String>,
    pub mime: String,
    #[ts(type = "number")]
    pub size: u64,
    pub sha256: String,
    pub render_type: RenderType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub canonical_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub display_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub extension: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub mtime_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin: Option<FileOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub is_executable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub batch_id: Option<String>,
}

/// The hint cannot turn executable or unknown bytes into active inline content.
pub fn routing(name: &str, hint: &str) -> Result<(&'static str, RenderType), ToolError> {
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (mime, auto) = match ext.as_str() {
        "png" => ("image/png", RenderType::Inline),
        "jpg" | "jpeg" | "jfif" => ("image/jpeg", RenderType::Inline),
        "webp" => ("image/webp", RenderType::Inline),
        "gif" => ("image/gif", RenderType::Inline),
        "bmp" => ("image/bmp", RenderType::Inline),
        "ico" => ("image/x-icon", RenderType::Inline),
        "avif" => ("image/avif", RenderType::Inline),
        "svg" => ("image/svg+xml", RenderType::Inline),
        "mp3" => ("audio/mpeg", RenderType::Inline),
        "wav" => ("audio/wav", RenderType::Inline),
        "ogg" | "opus" => ("audio/ogg", RenderType::Inline),
        "flac" => ("audio/flac", RenderType::Inline),
        "m4a" | "aac" => ("audio/mp4", RenderType::Inline),
        "mp4" | "m4v" => ("video/mp4", RenderType::Inline),
        "webm" => ("video/webm", RenderType::Inline),
        "mov" => ("video/quicktime", RenderType::Inline),
        "ogv" => ("video/ogg", RenderType::Inline),
        "pdf" => ("application/pdf", RenderType::Artifact),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            RenderType::Artifact,
        ),
        "xlsx" => (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            RenderType::Artifact,
        ),
        "pptx" => (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            RenderType::Artifact,
        ),
        "html" | "htm" | "xhtml" => ("text/html", RenderType::Artifact),
        "md" | "markdown" | "mdown" | "mkd" | "mdx" => ("text/markdown", RenderType::Artifact),
        "json" | "geojson" => ("application/json", RenderType::Artifact),
        "jsonl" | "ndjson" => ("application/x-ndjson", RenderType::Artifact),
        "ipynb" => ("application/x-ipynb+json", RenderType::Artifact),
        "csv" => ("text/csv", RenderType::Artifact),
        "tsv" => ("text/tab-separated-values", RenderType::Artifact),
        "xml" => ("application/xml", RenderType::Artifact),
        "css" | "scss" | "sass" | "less" => ("text/css", RenderType::Artifact),
        "js" | "jsx" | "mjs" | "cjs" => ("text/javascript", RenderType::Artifact),
        "ts" | "tsx" | "mts" | "cts" => ("text/typescript", RenderType::Artifact),
        "txt" | "log" | "rs" | "py" | "go" | "java" | "kt" | "c" | "h" | "cpp" | "hpp" | "cs"
        | "rb" | "php" | "swift" | "sql" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "rst"
        | "tex" | "diff" | "patch" => ("text/plain", RenderType::Artifact),
        "zip" | "jar" => ("application/zip", RenderType::Attachment),
        "gz" => ("application/gzip", RenderType::Attachment),
        "tar" => ("application/x-tar", RenderType::Attachment),
        "7z" => ("application/x-7z-compressed", RenderType::Attachment),
        "rar" => ("application/vnd.rar", RenderType::Attachment),
        "exe" | "com" | "scr" | "pif" => ("application/vnd.microsoft.portable-executable", RenderType::Attachment),
        "msi" => ("application/x-msi", RenderType::Attachment),
        "dmg" => ("application/x-apple-diskimage", RenderType::Attachment),
        "pkg" => ("application/x-newton-compatible-pkg", RenderType::Attachment),
        "sh" | "command" => ("application/x-sh", RenderType::Attachment),
        "ps1" => ("text/x-powershell", RenderType::Attachment),
        "bat" | "cmd" => ("application/x-bat", RenderType::Attachment),
        "vbs" => ("text/vbscript", RenderType::Attachment),
        "appimage" => ("application/x-executable", RenderType::Attachment),
        _ => ("application/octet-stream", RenderType::Attachment),
    };
    let executable = is_executable_ext(&ext);
    let render = match hint {
        "auto" => auto,
        "attachment" => RenderType::Attachment,
        "inline" if !executable && auto == RenderType::Inline => RenderType::Inline,
        "artifact" if !executable && auto != RenderType::Attachment => RenderType::Artifact,
        "inline" | "artifact" => auto,
        _ => {
            return Err(ToolError::failed(
                "display_hint must be auto, inline, artifact or attachment",
            ))
        }
    };
    Ok((mime, render))
}

/// Resolves and verifies that `raw` points to an existing regular file (not a directory).
pub fn validate_source(ws: &Workspace, raw: &str) -> Result<(PathBuf, fs::Metadata), ToolError> {
    if raw.trim().is_empty() {
        return Err(ToolError::failed("path cannot be empty"));
    }
    let source = ws.resolve_existing(raw)?;
    let metadata = fs::metadata(&source)
        .map_err(|_| ToolError::failed(format!("not found: {raw}")))?;
    if metadata.is_dir() {
        return Err(ToolError::failed(format!(
            "'{raw}' is a directory, not a file"
        )));
    }
    if !metadata.is_file() {
        return Err(ToolError::failed(format!(
            "'{raw}' must name a regular file"
        )));
    }
    if metadata.len() > MAX_BYTES {
        return Err(ToolError::failed("Send supports files up to 1 GiB"));
    }
    Ok((source, metadata))
}

pub fn deliver(
    ws: &Workspace,
    raw: &str,
    title: Option<String>,
    caption: Option<String>,
    hint: &str,
) -> Result<SentFile, ToolError> {
    deliver_with_batch(ws, raw, title, caption, hint, None)
}

pub fn deliver_with_batch(
    ws: &Workspace,
    raw: &str,
    title: Option<String>,
    caption: Option<String>,
    hint: &str,
    batch_id: Option<String>,
) -> Result<SentFile, ToolError> {
    let (source, pre_meta) = validate_source(ws, raw)?;
    let name = source
        .file_name()
        .ok_or_else(|| ToolError::failed("missing file name"))?
        .to_string_lossy()
        .into_owned();
    let (mime, render_type) = routing(&name, hint)?;
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let executable = is_executable_path(&source);
    let origin = classify_origin(ws, &source);
    let canonical_path = canonical_plain(&source);
    let display_path = display_path_for(ws, &source, origin);
    let modified_ms = mtime_ms(&pre_meta);

    let mut input = File::open(&source).map_err(io_error)?;
    let metadata = input.metadata().map_err(io_error)?;
    if !metadata.is_file() {
        return Err(ToolError::failed(format!(
            "'{raw}' must name a regular file"
        )));
    }
    if metadata.len() > MAX_BYTES {
        return Err(ToolError::failed("Send supports files up to 1 GiB"));
    }
    let id = DeliveryId::new();
    // Resolve before creating: an existing .yaca or sent symlink must not escape.
    let directory = ws.resolve_new_inside(&format!(".yaca/sent/{id}"))?;
    fs::create_dir_all(&directory).map_err(io_error)?;
    let result = (|| {
        let mut output = File::options()
            .write(true)
            .create_new(true)
            .open(directory.join("content"))
            .map_err(io_error)?;
        let mut digest = Sha256::new();
        let mut size = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = input.read(&mut buffer).map_err(io_error)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > MAX_BYTES {
                return Err(ToolError::failed("Send supports files up to 1 GiB"));
            }
            digest.update(&buffer[..count]);
            output.write_all(&buffer[..count]).map_err(io_error)?;
        }
        output.sync_all().map_err(io_error)?;
        let file = SentFile {
            id,
            title: title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| name.clone()),
            name,
            caption,
            mime: mime.into(),
            size,
            sha256: format!("{:x}", digest.finalize()),
            render_type,
            canonical_path: Some(canonical_path),
            display_path: Some(display_path),
            extension,
            mtime_ms: mtime_ms(&metadata).or(modified_ms),
            origin: Some(origin),
            is_executable: Some(executable),
            batch_id,
        };
        let manifest = serde_json::to_vec(&file).map_err(|e| ToolError::failed(e.to_string()))?;
        if manifest.len() > 64 * 1024 {
            return Err(ToolError::failed("delivery title or caption is too large"));
        }
        fs::write(directory.join("manifest.json"), manifest).map_err(io_error)?;
        Ok(file)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&directory);
    }
    result
}

/// Only delivery IDs are accepted; callers cannot use this as a general file server.
pub fn open(ws: &Workspace, id: &str) -> Result<(SentFile, PathBuf), ToolError> {
    if !id
        .strip_prefix("delivery_")
        .is_some_and(|raw| raw.len() == 32 && uuid::Uuid::parse_str(raw).is_ok())
    {
        return Err(ToolError::failed("invalid delivery id"));
    }
    let base = format!(".yaca/sent/{id}");
    let manifest = ws.resolve_existing_inside(&format!("{base}/manifest.json"))?;
    let path = ws.resolve_existing_inside(&format!("{base}/content"))?;
    if fs::metadata(&manifest).map_err(io_error)?.len() > 64 * 1024 {
        return Err(ToolError::failed("delivery metadata is too large"));
    }
    let bytes = fs::read(manifest).map_err(io_error)?;
    let file: SentFile =
        serde_json::from_slice(&bytes).map_err(|e| ToolError::failed(e.to_string()))?;
    if file.id.as_str() != id || !path.is_file() {
        return Err(ToolError::failed("invalid delivery"));
    }
    Ok((file, path))
}

pub fn preview(ws: &Workspace, id: &str) -> Result<String, ToolError> {
    let (file, path) = open(ws, id)?;
    let kind = match Path::new(&file.name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "docx" => Some(crate::office::Kind::Docx),
        "xlsx" => Some(crate::office::Kind::Xlsx),
        "pptx" => Some(crate::office::Kind::Pptx),
        _ => None,
    };
    if fs::metadata(&path).map_err(io_error)?.len() > 20 * 1024 * 1024 {
        return Err(ToolError::failed(
            "Preview supports files up to 20 MiB; download the original to view it",
        ));
    }
    let bytes = fs::read(path).map_err(io_error)?;
    match kind {
        Some(kind) => Ok(crate::office::read(kind, &bytes, &file.name)?.text),
        None => {
            String::from_utf8(bytes).map_err(|_| ToolError::failed("This file has no text preview"))
        }
    }
}

fn io_error(error: std::io::Error) -> ToolError {
    ToolError::failed(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn delivery_survives_source_changes_and_preserves_bytes() {
        let dir = TempDir::new();
        dir.write("report.csv", "a,b\n1,2\n");
        let ws = Workspace::open(dir.path()).unwrap();
        let file = deliver(&ws, "report.csv", Some("Report".into()), None, "auto").unwrap();
        dir.write("report.csv", "changed");
        let (saved, path) = open(&ws, file.id.as_str()).unwrap();
        assert_eq!(saved, file);
        assert_eq!(fs::read(path).unwrap(), b"a,b\n1,2\n");
        assert_eq!(file.sha256, format!("{:x}", Sha256::digest(b"a,b\n1,2\n")));
        assert_eq!(file.render_type, RenderType::Artifact);
        assert_eq!(preview(&ws, file.id.as_str()).unwrap(), "a,b\n1,2\n");
    }

    #[test]
    fn boundaries_and_non_files_are_rejected() {
        let dir = TempDir::new();
        let ws = Workspace::open(dir.path()).unwrap();
        for raw in ["../../secret", "missing", "."] {
            assert!(deliver(&ws, raw, None, None, "auto").is_err());
        }
        assert!(open(&ws, "../secret").is_err());
    }

    #[test]
    fn delivery_root_reopens_snapshots_from_isolated_workspaces() {
        let project = TempDir::new();
        let tree = TempDir::new();
        fs::create_dir(project.path().join(".yaca")).unwrap();
        tree.write("report.csv", "a,b\n1,2\n");
        let ws = Workspace::open(project.path())
            .unwrap()
            .in_tree(tree.path())
            .unwrap();
        let file = deliver(&ws, "report.csv", None, None, "auto").unwrap();
        let reader = Workspace::open(root(&ws)).unwrap();
        let (saved, path) = open(&reader, file.id.as_str()).unwrap();
        assert_eq!(saved, file);
        assert_eq!(fs::read(path).unwrap(), b"a,b\n1,2\n");
        assert_eq!(root(&ws), ws.home());
    }

    #[test]
    fn routing_covers_media_documents_and_untrusted_extensions() {
        assert_eq!(routing("png", "auto").unwrap().1, RenderType::Attachment);
        for (name, render) in [
            ("image.SVG", RenderType::Inline),
            ("audio.mp3", RenderType::Inline),
            ("video.webm", RenderType::Inline),
            ("report.docx", RenderType::Artifact),
            ("table.xlsx", RenderType::Artifact),
            ("deck.pptx", RenderType::Artifact),
            ("page.html", RenderType::Artifact),
            ("notes.md", RenderType::Artifact),
            ("data.json", RenderType::Artifact),
            ("report.pdf", RenderType::Artifact),
            ("archive.tar.gz", RenderType::Attachment),
            ("app.exe", RenderType::Attachment),
        ] {
            assert_eq!(routing(name, "auto").unwrap().1, render, "{name}");
        }
        assert_eq!(
            routing("app.exe", "inline").unwrap().1,
            RenderType::Attachment
        );
        assert_eq!(
            routing("pic.png", "attachment").unwrap().1,
            RenderType::Attachment
        );
        for ext in EXECUTABLE_EXTENSIONS {
            let name = format!("payload.{ext}");
            assert_eq!(routing(&name, "auto").unwrap().1, RenderType::Attachment, "{name}");
            assert_eq!(routing(&name, "inline").unwrap().1, RenderType::Attachment, "{name}");
            assert_eq!(routing(&name, "artifact").unwrap().1, RenderType::Attachment, "{name}");
        }
        assert!(routing("x.txt", "unknown").is_err());
    }

    #[test]
    fn deliver_populates_metadata_and_rejects_missing_or_directory() {
        let dir = TempDir::new();
        dir.mkdir("reports");
        dir.write("reports/lab4.docx", "fake-docx");
        dir.write("tools/setup.PS1", "Write-Host hi");
        let ws = Workspace::open(dir.path()).unwrap();

        let doc = deliver(&ws, "reports/lab4.docx", Some("Lab 4".into()), Some("Final".into()), "auto").unwrap();
        assert_eq!(doc.display_path.as_deref(), Some("reports/lab4.docx"));
        assert!(doc.canonical_path.as_deref().is_some_and(|p| p.ends_with("lab4.docx") && !p.starts_with(r"\\?\")));
        assert_eq!(doc.extension.as_deref(), Some("docx"));
        assert_eq!(doc.origin, Some(FileOrigin::Workspace));
        assert_eq!(doc.is_executable, Some(false));
        assert!(doc.mtime_ms.is_some());
        assert_eq!(doc.batch_id, None);

        let script = deliver(&ws, "tools/setup.PS1", None, None, "auto").unwrap();
        assert_eq!(script.extension.as_deref(), Some("ps1"));
        assert_eq!(script.is_executable, Some(true));
        assert_eq!(script.render_type, RenderType::Attachment);

        let missing = validate_source(&ws, "reports/missing.docx").unwrap_err();
        assert!(missing.to_string().contains("not found"), "{missing}");
        let is_dir = validate_source(&ws, "reports").unwrap_err();
        assert!(is_dir.to_string().contains("directory"), "{is_dir}");
    }

    #[test]
    fn classifies_workspace_temp_and_external_origins() {
        let ws_dir = TempDir::new();
        ws_dir.write("inside.txt", "ok");
        let ws = Workspace::open(ws_dir.path()).unwrap();
        let inside = ws.resolve_existing("inside.txt").unwrap();

        let temp_dir = TempDir::new();
        temp_dir.write("scratch.txt", "tmp");
        let temp_file = fs::canonicalize(temp_dir.path().join("scratch.txt")).unwrap();

        let ext_dir = TempDir::new();
        ext_dir.write("outside.txt", "ext");
        let ext_file = fs::canonicalize(ext_dir.path().join("outside.txt")).unwrap();

        let fake_temps = vec![fs::canonicalize(temp_dir.path()).unwrap()];
        assert_eq!(classify_origin_with_temps(&ws, &inside, &fake_temps), FileOrigin::Workspace);
        assert_eq!(classify_origin_with_temps(&ws, &temp_file, &fake_temps), FileOrigin::Temp);
        assert_eq!(classify_origin_with_temps(&ws, &ext_file, &fake_temps), FileOrigin::External);
        // Real system temp dir should classify an outside TempDir file as Temp.
        assert_eq!(classify_origin(&ws, &temp_file), FileOrigin::Temp);
    }

    #[test]
    fn executable_detection_matches_all_listed_extensions() {
        for ext in [
            "exe", "msi", "bat", "cmd", "ps1", "vbs", "scr", "com", "pif", "sh", "appimage",
            "command", "dmg", "pkg",
        ] {
            assert!(is_executable_path(Path::new(&format!("run.{ext}"))), "{ext}");
            assert!(
                is_executable_path(Path::new(&format!("run.{}", ext.to_ascii_uppercase()))),
                "{ext} upper"
            );
        }
        for ext in ["ps1", "sh", "bat", "cmd"] {
            assert!(is_text_script_ext(ext), "{ext}");
        }
        for ext in ["pdf", "docx", "png", "svg", "html", "md", "rs", "txt", "zip"] {
            assert!(!is_executable_path(Path::new(&format!("file.{ext}"))), "{ext}");
            assert!(!is_text_script_ext(ext), "{ext}");
        }
    }

    #[test]
    fn deserializes_legacy_sent_file_payload_without_new_fields() {
        let raw = r#"{
            "id": "delivery_00000000000000000000000000000001",
            "name": "legacy.pdf",
            "title": "Legacy Report",
            "caption": null,
            "mime": "application/pdf",
            "size": 1234,
            "sha256": "deadbeef",
            "renderType": "artifact"
        }"#;
        let parsed: SentFile = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.name, "legacy.pdf");
        assert_eq!(parsed.title, "Legacy Report");
        assert_eq!(parsed.size, 1234);
        assert_eq!(parsed.render_type, RenderType::Artifact);
        assert_eq!(parsed.canonical_path, None);
        assert_eq!(parsed.display_path, None);
        assert_eq!(parsed.extension, None);
        assert_eq!(parsed.mtime_ms, None);
        assert_eq!(parsed.origin, None);
        assert_eq!(parsed.is_executable, None);
        assert_eq!(parsed.batch_id, None);
    }
}
