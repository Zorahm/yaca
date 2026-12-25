//! Read-only preview protocol and metadata/extraction commands for workspace files.
//!
//! Strictly confined to the active session's workspace roots (or project root when
//! no session is active) using the same boundary rules as `resolve_picture_target`.

use std::io::Read;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::Serialize;
use tauri::http::{Request, Response};
use tauri::{AppHandle, Manager, State};

use crate::sent::{decode_hex, serve_file};
use crate::state::AppState;
use crate::{resolve_picture_handle, resolve_picture_target, save_copy_to};

const MAX_OFFICE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 40 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewKind {
    Image,
    Pdf,
    Audio,
    Video,
    Font,
    Office,
    Archive,
    Text,
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedImage {
    pub name: String,
    pub data_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub compressed_size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFilePreview {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub kind: PreviewKind,
    pub text: Option<String>,
    pub embedded_images: Vec<EmbeddedImage>,
    pub archive_entries: Vec<ArchiveEntry>,
    pub truncated: bool,
}

pub fn response(app: &AppHandle, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    match serve(app, &request) {
        Ok(response) => response,
        Err(why) => Response::builder()
            .status(400)
            .body(why.into_bytes())
            .unwrap_or_default(),
    }
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

fn serve(app: &AppHandle, request: &Request<Vec<u8>>) -> Result<Response<Vec<u8>>, String> {
    if request.method() != "GET" && request.method() != "HEAD" {
        return Err("Unsupported method".into());
    }
    let query = request.uri().query().ok_or("Missing query")?;
    let root_hex = query_param(query, "root").ok_or("Missing root")?;
    let path_hex = query_param(query, "path").ok_or("Missing path")?;
    let root = decode_hex(root_hex).map_err(|_| "Invalid root")?;
    let path = decode_hex(path_hex).map_err(|_| "Invalid path")?;
    let session = match query_param(query, "session") {
        Some(hex) if !hex.is_empty() => Some(decode_hex(hex).map_err(|_| "Invalid session")?),
        _ => None,
    };

    let state = app.state::<AppState>();
    let target = resolve_from_state(&state, &root, &path, session.as_deref())?;
    if !target.is_file() {
        return Err("Not a regular file".into());
    }
    let (mime, _) = classify_path(&target);
    serve_file(request, &target, mime)
}

fn resolve_from_state(
    state: &State<'_, AppState>,
    project: &str,
    path: &str,
    session: Option<&str>,
) -> Result<PathBuf, String> {
    let (handle, root) = resolve_picture_handle(state, project, session)?;
    resolve_picture_target(handle, root, path)
}

/// Classifies a workspace file path into a safe MIME type and preview kind.
///
/// HTML and SVG are never returned as executable MIME types for the raw protocol;
/// they are rendered in the frontend via sandboxed `srcDoc` or safe `<img>` data URLs.
pub(crate) fn classify_path(path: &Path) -> (&'static str, PreviewKind) {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => ("image/png", PreviewKind::Image),
        "jpg" | "jpeg" | "jfif" => ("image/jpeg", PreviewKind::Image),
        "gif" => ("image/gif", PreviewKind::Image),
        "webp" => ("image/webp", PreviewKind::Image),
        "bmp" => ("image/bmp", PreviewKind::Image),
        "ico" => ("image/x-icon", PreviewKind::Image),
        "avif" => ("image/avif", PreviewKind::Image),
        "svg" => ("image/svg+xml", PreviewKind::Text),
        "pdf" => ("application/pdf", PreviewKind::Pdf),
        "mp3" => ("audio/mpeg", PreviewKind::Audio),
        "wav" => ("audio/wav", PreviewKind::Audio),
        "ogg" | "opus" => ("audio/ogg", PreviewKind::Audio),
        "flac" => ("audio/flac", PreviewKind::Audio),
        "m4a" | "aac" => ("audio/mp4", PreviewKind::Audio),
        "mp4" | "m4v" => ("video/mp4", PreviewKind::Video),
        "webm" => ("video/webm", PreviewKind::Video),
        "mov" => ("video/quicktime", PreviewKind::Video),
        "ogv" => ("video/ogg", PreviewKind::Video),
        "ttf" => ("font/ttf", PreviewKind::Font),
        "otf" => ("font/otf", PreviewKind::Font),
        "woff" => ("font/woff", PreviewKind::Font),
        "woff2" => ("font/woff2", PreviewKind::Font),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            PreviewKind::Office,
        ),
        "xlsx" => (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            PreviewKind::Office,
        ),
        "pptx" => (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            PreviewKind::Office,
        ),
        "zip" | "jar" => ("application/zip", PreviewKind::Archive),
        "gz" => ("application/gzip", PreviewKind::Binary),
        "tar" => ("application/x-tar", PreviewKind::Binary),
        "7z" => ("application/x-7z-compressed", PreviewKind::Binary),
        "wasm" => ("application/wasm", PreviewKind::Binary),
        "sqlite" | "db" => ("application/vnd.sqlite3", PreviewKind::Binary),
        _ => {
            if yaca_core::picture::is_picture(path) {
                ("application/octet-stream", PreviewKind::Image)
            } else if is_pdf_magic(path) {
                ("application/pdf", PreviewKind::Pdf)
            } else {
                ("application/octet-stream", PreviewKind::Binary)
            }
        }
    }
}

fn is_pdf_magic(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 5];
    f.read_exact(&mut head).is_ok() && &head == b"%PDF-"
}

/// Whether the file on disk is a raster image supported by the desktop viewer
/// (either a model-supported raster format or byte-verified ICO/AVIF).
pub(crate) fn is_supported_image(path: &Path) -> bool {
    if yaca_core::picture::is_picture(path) {
        return true;
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 64];
    let Ok(n) = f.read(&mut head) else {
        return false;
    };
    sniff_extra_image_mime(&head[..n]).is_some()
}

/// Loads a workspace image as a `data:` URL for the interactive viewer.
///
/// Delegates PNG/JPEG/GIF/WebP/BMP to `yaca_core::picture::original`, and adds
/// byte-verified ICO and AVIF support for desktop previewing without changing
/// what vision models receive.
pub(crate) fn load_image_data(path: &Path) -> Result<String, String> {
    match yaca_core::picture::original(path) {
        Ok(url) => Ok(url),
        Err(yaca_core::picture::PictureError::NotAPicture) => load_browser_image_data(path),
        Err(err) => Err(err.to_string()),
    }
}

fn load_browser_image_data(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err("Image is larger than 40 MB".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mime = sniff_extra_image_mime(&bytes)
        .ok_or_else(|| "not an image in a supported format".to_string())?;
    Ok(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
}

fn sniff_extra_image_mime(bytes: &[u8]) -> Option<&'static str> {
    // ICO header: reserved 0x0000, type 0x0001 (icon) or 0x0002 (cursor), count >= 1.
    if bytes.len() >= 6
        && bytes[0] == 0
        && bytes[1] == 0
        && (bytes[2] == 1 || bytes[2] == 2)
        && bytes[3] == 0
        && (bytes[4] != 0 || bytes[5] != 0)
    {
        return Some("image/x-icon");
    }
    // AVIF ISO BMFF header: box size (4 bytes), "ftyp", major/compatible brand "avif" or "avis".
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("image/avif");
        }
        // Check compatible brands inside the ftyp box (bounded to first 64 bytes).
        let end = bytes.len().min(64);
        if bytes[12..end]
            .chunks_exact(4)
            .any(|chunk| chunk == b"avif" || chunk == b"avis")
        {
            return Some("image/avif");
        }
    }
    None
}

fn office_kind(path: &Path) -> Option<yaca_core::office::Kind> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "docx" => Some(yaca_core::office::Kind::Docx),
        "xlsx" => Some(yaca_core::office::Kind::Xlsx),
        "pptx" => Some(yaca_core::office::Kind::Pptx),
        _ => None,
    }
}

fn inspect_file(target: &Path) -> Result<WorkspaceFilePreview, String> {
    let meta = std::fs::metadata(target).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    let size = meta.len();
    let name = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (mime, kind) = classify_path(target);

    let mut preview = WorkspaceFilePreview {
        name: name.clone(),
        mime: mime.into(),
        size,
        kind,
        text: None,
        embedded_images: Vec::new(),
        archive_entries: Vec::new(),
        truncated: false,
    };

    if kind == PreviewKind::Office {
        if size > MAX_OFFICE_BYTES {
            return Err("Preview supports Office documents up to 20 MiB".into());
        }
        if let Some(okind) = office_kind(target) {
            let bytes = std::fs::read(target).map_err(|e| e.to_string())?;
            let extracted =
                yaca_core::office::read(okind, &bytes, &name).map_err(|e| e.to_string())?;
            preview.text = Some(extracted.text);
            preview.truncated = extracted.truncated;
            for media in extracted
                .media
                .into_iter()
                .take(yaca_core::office::MAX_PICTURES)
            {
                if let Ok(pic) = yaca_core::picture::prepare(media.bytes) {
                    preview.embedded_images.push(EmbeddedImage {
                        name: media.name,
                        data_url: format!("data:{};base64,{}", pic.media_type, pic.data),
                    });
                }
            }
        }
    } else if kind == PreviewKind::Archive {
        let file = std::fs::File::open(target).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let total = archive.len();
        preview.truncated = total > MAX_ARCHIVE_ENTRIES;
        for index in 0..total.min(MAX_ARCHIVE_ENTRIES) {
            if let Ok(entry) = archive.by_index_raw(index) {
                preview.archive_entries.push(ArchiveEntry {
                    name: entry.name().to_string(),
                    size: entry.size(),
                    compressed_size: entry.compressed_size(),
                    is_dir: entry.is_dir(),
                });
            }
        }
    }

    Ok(preview)
}

#[tauri::command]
pub async fn workspace_file_info(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<WorkspaceFilePreview, String> {
    let (handle, root) = resolve_picture_handle(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        let target = resolve_picture_target(handle, root, &path)?;
        inspect_file(&target)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_workspace_file(
    app: AppHandle,
    state: State<'_, AppState>,
    project: String,
    path: String,
    title: Option<String>,
    session: Option<String>,
) -> Result<bool, String> {
    let (handle, root) = resolve_picture_handle(&state, &project, session.as_deref())?;
    let source = tauri::async_runtime::spawn_blocking(move || {
        let source = resolve_picture_target(handle, root, &path)?;
        if !source.is_file() {
            return Err("Not a regular file".into());
        }
        Ok::<_, String>(source)
    })
    .await
    .map_err(|e| e.to_string())??;
    let default_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let Some(destination) =
        crate::pick_save_path(&app, &default_name, title.as_deref(), None).await?
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        save_copy_to(&source, &destination).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}

/// Pure test helper mirroring protocol resolution without an AppHandle.
#[cfg(test)]
fn serve_project_request(root: &Path, request: &Request<Vec<u8>>) -> Result<Response<Vec<u8>>, String> {
    if request.method() != "GET" && request.method() != "HEAD" {
        return Err("Unsupported method".into());
    }
    let query = request.uri().query().ok_or("Missing query")?;
    let path_hex = query_param(query, "path").ok_or("Missing path")?;
    let path = decode_hex(path_hex).map_err(|_| "Invalid path")?;
    let target = crate::resolve_project_file(root, &path)?;
    if !target.is_file() {
        return Err("Not a regular file".into());
    }
    let (mime, _) = classify_path(&target);
    serve_file(request, &target, mime)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn hex(s: &str) -> String {
        s.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn classifies_media_documents_fonts_and_archives() {
        assert_eq!(
            classify_path(Path::new("chart.PNG")),
            ("image/png", PreviewKind::Image)
        );
        assert_eq!(
            classify_path(Path::new("favicon.ico")),
            ("image/x-icon", PreviewKind::Image)
        );
        assert_eq!(
            classify_path(Path::new("photo.avif")),
            ("image/avif", PreviewKind::Image)
        );
        assert_eq!(
            classify_path(Path::new("report.pdf")),
            ("application/pdf", PreviewKind::Pdf)
        );
        assert_eq!(
            classify_path(Path::new("clip.mp4")),
            ("video/mp4", PreviewKind::Video)
        );
        assert_eq!(
            classify_path(Path::new("voice.mp3")),
            ("audio/mpeg", PreviewKind::Audio)
        );
        assert_eq!(
            classify_path(Path::new("ui.woff2")),
            ("font/woff2", PreviewKind::Font)
        );
        assert_eq!(
            classify_path(Path::new("deck.pptx")).1,
            PreviewKind::Office
        );
        assert_eq!(
            classify_path(Path::new("bundle.zip")),
            ("application/zip", PreviewKind::Archive)
        );
    }

    #[test]
    fn sniffs_ico_and_avif_headers_and_rejects_text() {
        let ico = [0u8, 0, 1, 0, 1, 0, 16, 16];
        assert_eq!(sniff_extra_image_mime(&ico), Some("image/x-icon"));

        let avif = b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00mif1avif";
        assert_eq!(sniff_extra_image_mime(avif), Some("image/avif"));

        assert_eq!(sniff_extra_image_mime(b"<html>fake</html>"), None);
    }

    #[test]
    fn inspects_zip_archives_without_extracting() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("bundle.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("docs/readme.txt", opts).unwrap();
            writer.write_all(b"hello world").unwrap();
            writer.finish().unwrap();
        }
        let info = inspect_file(&zip_path).unwrap();
        assert_eq!(info.kind, PreviewKind::Archive);
        assert_eq!(info.archive_entries.len(), 1);
        assert_eq!(info.archive_entries[0].name, "docs/readme.txt");
        assert_eq!(info.archive_entries[0].size, 11);
        assert!(!info.truncated);
    }

    #[test]
    fn protocol_serves_workspace_files_with_ranges_and_rejects_escapes() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("doc.pdf"), b"%PDF-1.7\nbody").unwrap();
        std::fs::write(root.join("clip.mp4"), b"0123456789").unwrap();
        std::fs::write(base.path().join("secret.pdf"), b"%PDF-secret").unwrap();

        let pdf_req = Request::builder()
            .uri(format!("preview://localhost/file?path={}", hex("doc.pdf")))
            .body(Vec::new())
            .unwrap();
        let pdf_res = serve_project_request(&root, &pdf_req).unwrap();
        assert_eq!(pdf_res.status(), 200);
        assert_eq!(pdf_res.headers()["Content-Type"], "application/pdf");
        assert_eq!(pdf_res.headers()["X-Content-Type-Options"], "nosniff");
        // PDF must not get sandbox CSP so browser PDF viewer can render it.
        assert!(!pdf_res.headers().contains_key("Content-Security-Policy"));

        let mut range_req = Request::builder()
            .uri(format!("preview://localhost/file?path={}", hex("clip.mp4")))
            .body(Vec::new())
            .unwrap();
        range_req
            .headers_mut()
            .insert("range", "bytes=1-4".parse().unwrap());
        let range_res = serve_project_request(&root, &range_req).unwrap();
        assert_eq!(range_res.status(), 206);
        assert_eq!(range_res.body(), b"1234");
        assert!(range_res.headers().contains_key("Content-Security-Policy"));

        let escape_req = Request::builder()
            .uri(format!(
                "preview://localhost/file?path={}",
                hex("../secret.pdf")
            ))
            .body(Vec::new())
            .unwrap();
        assert!(serve_project_request(&root, &escape_req).is_err());
    }
}
