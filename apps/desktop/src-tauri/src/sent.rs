//! A read-only protocol over delivery snapshots, never arbitrary workspace files.

use std::io::{Read, Seek, SeekFrom};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use tauri::http::{HeaderValue, Request, Response};
use yaca_core::Workspace;

const MAX_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
const PDF_STRICT_CSP: &str =
    "default-src 'none'; object-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:";

pub fn response(app: Option<&tauri::AppHandle>, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    match serve(app, &request) {
        Ok(response) => response,
        Err(why) => Response::builder()
            .status(400)
            .body(why.into_bytes())
            .unwrap_or_default(),
    }
}

fn has_pdf_magic(path: &std::path::Path) -> Result<bool, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 5];
    let n = f.read(&mut magic).map_err(|e| e.to_string())?;
    Ok(n == 5 && &magic == b"%PDF-")
}

fn workspace(root: &str) -> Result<Workspace, String> {
    Workspace::open(crate::project_path(root)?).map_err(|e| e.to_string())
}

pub(crate) fn decode_hex(hex: &str) -> Result<String, String> {
    if hex.len() > 32768 || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid parameter".into());
    }
    let bytes: Result<Vec<u8>, _> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect();
    String::from_utf8(bytes.map_err(|_| "Invalid parameter")?)
        .map_err(|_| "Invalid parameter".into())
}

fn serve(
    app: Option<&tauri::AppHandle>,
    request: &Request<Vec<u8>>,
) -> Result<Response<Vec<u8>>, String> {
    if request.method() != "GET" && request.method() != "HEAD" {
        return Err("Unsupported method".into());
    }
    let root = request
        .uri()
        .query()
        .and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("root="))
        })
        .ok_or("Missing root")?;
    let root = decode_hex(root).map_err(|_| "Invalid root")?;
    let ws = match app {
        Some(app) => Workspace::open(crate::allowed_project(app, &root)?).map_err(|e| e.to_string())?,
        None => workspace(&root)?,
    };
    let (file, path) = yaca_core::sent::open(&ws, request.uri().path().trim_start_matches('/'))
        .map_err(|e| e.to_string())?;
    // Re-derive the MIME type from the filename and verify PDF magic bytes so a
    // tampered manifest cannot bypass the sandbox CSP with fake `application/pdf`.
    let (derived_mime, _) =
        yaca_core::sent::routing(&file.name, "auto").map_err(|e| e.to_string())?;
    let mut effective_mime = if derived_mime == file.mime {
        derived_mime
    } else {
        "application/octet-stream"
    };
    if effective_mime == "application/pdf" && !has_pdf_magic(&path)? {
        effective_mime = "application/octet-stream";
    }
    let mut resp = serve_file(request, &path, effective_mime)?;
    if effective_mime == "application/pdf"
        && !resp.headers().contains_key("Content-Security-Policy")
    {
        resp.headers_mut().insert(
            "Content-Security-Policy",
            HeaderValue::from_static(PDF_STRICT_CSP),
        );
    }
    Ok(resp)
}

pub(crate) fn serve_file(
    request: &Request<Vec<u8>>,
    path: &std::path::Path,
    mime: &str,
) -> Result<Response<Vec<u8>>, String> {
    let mut input = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let size = input.metadata().map_err(|e| e.to_string())?.len();
    let range = request.headers().get("range").and_then(|s| s.to_str().ok());
    let (start, end) = match range {
        Some(range) => match byte_range(range, size) {
            Some(range) => range,
            None => {
                return Response::builder()
                    .status(416)
                    .header("Content-Range", format!("bytes */{size}"))
                    .body(Vec::new())
                    .map_err(|e| e.to_string())
            }
        },
        None => (0, size.saturating_sub(1)),
    };
    let count = if size == 0 { 0 } else { end - start + 1 };
    let mut builder = Response::builder()
        .status(if range.is_some() { 206 } else { 200 })
        .header("Content-Type", mime)
        .header("Accept-Ranges", "bytes")
        .header("Content-Length", count)
        .header("X-Content-Type-Options", "nosniff");
    // Sandboxing the PDF response also disables browser PDF plugins.
    if mime != "application/pdf" {
        builder = builder.header(
            "Content-Security-Policy",
            "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:",
        );
    }
    if range.is_some() {
        builder = builder.header("Content-Range", format!("bytes {start}-{end}/{size}"));
    }
    let mut body = Vec::new();
    if request.method() != "HEAD" {
        if count > MAX_PREVIEW_BYTES {
            return Err("Preview request exceeds 64 MiB; download the file instead".into());
        }
        input
            .seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        input
            .take(count)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
    }
    builder.body(body).map_err(|e| e.to_string())
}

pub(crate) fn byte_range(header: &str, size: u64) -> Option<(u64, u64)> {
    if size == 0 {
        return None;
    }
    let (first, last) = header.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = if first.is_empty() {
        let suffix: u64 = last.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        (size.saturating_sub(suffix), size - 1)
    } else {
        let start = first.parse::<u64>().ok()?;
        let end = if last.is_empty() {
            size - 1
        } else {
            last.parse::<u64>().ok()?.min(size - 1)
        };
        (start, end)
    };
    if start >= size || end < start {
        return None;
    }
    // Media clients request an open-ended range. Bound each IPC response.
    Some((start, end.min(start.saturating_add(8 * 1024 * 1024 - 1))))
}

#[tauri::command]
pub async fn sent_preview(
    app: tauri::AppHandle,
    project: String,
    id: String,
) -> Result<String, String> {
    let root = crate::allowed_project(&app, &project)?;
    tauri::async_runtime::spawn_blocking(move || {
        let ws = Workspace::open(root).map_err(|e| e.to_string())?;
        yaca_core::sent::preview(&ws, &id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn sent_image_data_in_root(root: std::path::PathBuf, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ws = Workspace::open(root).map_err(|e| e.to_string())?;
        let (file, path) = yaca_core::sent::open(&ws, &id).map_err(|e| e.to_string())?;
        let (mime, _) = yaca_core::sent::routing(&file.name, "auto").map_err(|e| e.to_string())?;
        if !mime.starts_with("image/") || mime != file.mime {
            return Err("The delivery is not an image".into());
        }
        let input = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        input
            .take(MAX_PREVIEW_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_PREVIEW_BYTES {
            return Err("Image exceeds 64 MiB".into());
        }
        Ok(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn sent_image_data(
    app: tauri::AppHandle,
    project: String,
    id: String,
) -> Result<String, String> {
    let root = crate::allowed_project(&app, &project)?;
    sent_image_data_in_root(root, id).await
}

#[tauri::command]
pub async fn save_sent_file(
    app: tauri::AppHandle,
    project: String,
    id: String,
    title: Option<String>,
) -> Result<bool, String> {
    let root = crate::allowed_project(&app, &project)?;
    let (file, source) = tauri::async_runtime::spawn_blocking(move || {
        let ws = Workspace::open(root).map_err(|e| e.to_string())?;
        yaca_core::sent::open(&ws, &id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    let Some(destination) =
        crate::pick_save_path(&app, &file.name, title.as_deref(), None).await?
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        crate::save_copy_to(&source, &destination).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}

#[cfg(test)]
async fn save_sent_file_to(
    project: String,
    id: String,
    destination: std::path::PathBuf,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_, source) =
            yaca_core::sent::open(&workspace(&project)?, &id).map_err(|e| e.to_string())?;
        crate::save_copy_to(&source, &destination).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_delivery_keeps_its_bytes_for_copy_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        std::fs::write(dir.path().join("shot.svg"), svg).unwrap();
        let ws = workspace(root).unwrap();
        let file = yaca_core::sent::deliver(&ws, "shot.svg", None, None, "auto").unwrap();
        let id = file.id.to_string();
        let (_, snapshot) = yaca_core::sent::open(&ws, &id).unwrap();
        let destination = dir.path().join("saved.svg");
        std::fs::write(&destination, b"old contents").unwrap();

        let ws_root = dir.path().canonicalize().unwrap();
        let root_owned = root.to_string();
        let snap_clone = snapshot.clone();
        let dest_clone = destination.clone();
        tauri::async_runtime::block_on(async move {
            let data = sent_image_data_in_root(ws_root, id.clone()).await.unwrap();
            let encoded = data.strip_prefix("data:image/svg+xml;base64,").unwrap();
            assert_eq!(BASE64.decode(encoded).unwrap(), svg);
            save_sent_file_to(root_owned.clone(), id.clone(), snap_clone)
                .await
                .unwrap();
            save_sent_file_to(root_owned, id, dest_clone)
                .await
                .unwrap();
        });

        assert_eq!(std::fs::read(snapshot).unwrap(), svg);
        assert_eq!(std::fs::read(destination).unwrap(), svg);
    }

    #[test]
    fn protocol_serves_only_snapshots_and_supports_partial_media_requests() {
        let root = std::env::temp_dir().join(format!(
            "yaca-send-protocol-{}",
            yaca_core::id::SessionId::new()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("clip.mp4"), b"0123456789").unwrap();
        let ws = Workspace::open(&root).unwrap();
        let file = yaca_core::sent::deliver(&ws, "clip.mp4", None, None, "auto").unwrap();
        let encoded: String = root
            .to_string_lossy()
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let uri = format!("sent://localhost/{}?root={encoded}&v=1700000000000", file.id);
        let request = || Request::builder().uri(&uri).body(Vec::new()).unwrap();
        let full = response(None, request());
        assert_eq!(full.status(), 200);
        assert_eq!(full.body(), b"0123456789");
        assert_eq!(full.headers()["Content-Type"], "video/mp4");
        let mut partial = request();
        partial
            .headers_mut()
            .insert("range", "bytes=2-5".parse().unwrap());
        let partial = response(None, partial);
        assert_eq!(partial.status(), 206);
        assert_eq!(partial.headers()["Content-Range"], "bytes 2-5/10");
        assert_eq!(partial.body(), b"2345");
        let mut head = request();
        *head.method_mut() = tauri::http::Method::HEAD;
        let head = response(None, head);
        assert!(head.body().is_empty());
        assert_eq!(head.headers()["Content-Length"], "10");
        let invalid = Request::builder()
            .uri(format!("sent://localhost/../../clip.mp4?root={encoded}"))
            .body(Vec::new())
            .unwrap();
        assert_eq!(response(None, invalid).status(), 400);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn spoofed_pdf_manifest_cannot_bypass_sandbox_csp() {
        let root = std::env::temp_dir().join(format!(
            "yaca-send-pdf-spoof-{}",
            yaca_core::id::SessionId::new()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("fake.pdf"), b"<script>alert(1)</script>").unwrap();
        let ws = Workspace::open(&root).unwrap();
        let file = yaca_core::sent::deliver(&ws, "fake.pdf", None, None, "auto").unwrap();
        let encoded: String = root
            .to_string_lossy()
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let uri = format!("sent://localhost/{}?root={encoded}", file.id);
        let resp = response(None, Request::builder().uri(&uri).body(Vec::new()).unwrap());
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers()["Content-Type"], "application/octet-stream");
        assert!(resp.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap()
            .contains("sandbox"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn media_ranges_cover_suffixes_limits_and_invalid_requests() {
        assert_eq!(byte_range("bytes=0-3", 10), Some((0, 3)));
        assert_eq!(byte_range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(byte_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(byte_range("bytes=0-99", 10), Some((0, 9)));
        assert_eq!(
            byte_range("bytes=0-", 99_000_000),
            Some((0, 8 * 1024 * 1024 - 1))
        );
        for header in [
            "bytes=10-",
            "bytes=5-2",
            "bytes=-0",
            "bytes=0-1,3-4",
            "invalid",
        ] {
            assert_eq!(byte_range(header, 10), None);
        }
        assert_eq!(byte_range("bytes=0-", 0), None);
    }
}
