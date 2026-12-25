//! Safe native local-file commands for artifacts presented by the `Send` tool.
//!
//! Instead of granting the webview broad `opener` permissions over arbitrary disk
//! paths, every command checks that the requested path either lies inside an
//! allowed workspace root (live session roots, registered project roots, or
//! service roots) or matches a canonical path explicitly emitted by `Send` in a
//! live or replayed session. `open_presented_file` additionally blocks every
//! executable extension from [`yaca_core::sent::EXECUTABLE_EXTENSIONS`].

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, State};
use yaca_core::sent::{canonical_plain, is_executable_path, mtime_ms};

use crate::settings::AppSettings;
use crate::state::AppState;

const MAX_STATUS_PATHS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentedFileStatus {
    pub path: String,
    pub exists: bool,
    pub size_bytes: Option<u64>,
    pub mtime_ms: Option<u64>,
}

/// Normalizes a filesystem path into a stable key for allowlist comparison.
///
/// Strips Windows verbatim prefixes (`\\?\` / `\\?\UNC\`), normalizes separators
/// to `/`, and lowercases on Windows so drive letter and case differences do not
/// cause false negatives or bypasses.
pub(crate) fn normalize_key(path: &Path) -> String {
    let mut text = canonical_plain(path).replace('\\', "/");
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    #[cfg(windows)]
    {
        text = text.to_ascii_lowercase();
    }
    text
}

pub(crate) fn normalize_key_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return None;
    }
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| lexical_normalize(path));
    Some(normalize_key(&resolved))
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_under_root(target_key: &str, root: &Path) -> bool {
    let root_key = normalize_key(root);
    if root_key.is_empty() {
        return false;
    }
    if target_key == root_key {
        return true;
    }
    let prefix = if root_key.ends_with('/') {
        root_key
    } else {
        format!("{root_key}/")
    };
    target_key.starts_with(&prefix)
}

fn is_key_allowed(key: &str, roots: &[PathBuf], presented: &HashSet<String>) -> bool {
    if presented.contains(key) {
        return true;
    }
    roots.iter().any(|root| is_under_root(key, root))
}

fn collect_allowed_roots(state: &AppState) -> Result<Vec<PathBuf>, String> {
    let mut roots = Vec::new();
    let push_dir = |roots: &mut Vec<PathBuf>, path: PathBuf| {
        if let Ok(canon) = fs::canonicalize(&path) {
            if canon.is_dir() && !roots.contains(&canon) {
                roots.push(canon);
            }
        }
    };

    if let Ok(dir) = crate::config_dir() {
        for service in ["conversations", "scratch"] {
            push_dir(&mut roots, dir.join(service));
        }
        let settings = AppSettings::load_strict(&dir)
            .map_err(|e| format!("could not read application settings: {e}"))?;
        for root in settings.projects() {
            push_dir(&mut roots, root.to_path_buf());
            for extra in &settings.project_details(root).additional_folders {
                push_dir(&mut roots, extra.to_path_buf());
            }
        }
    }

    for (handle, proj) in state.live() {
        push_dir(&mut roots, handle.workspace_root());
        if let Some(meta) = handle.meta() {
            for extra in meta.additional_roots {
                push_dir(&mut roots, PathBuf::from(extra));
            }
        }
        if let Some(delivery_root) = handle.state().delivery_root {
            push_dir(&mut roots, PathBuf::from(delivery_root));
        }
        if let Ok(canon_proj) = crate::project_path(&proj) {
            push_dir(&mut roots, canon_proj);
        }
    }

    Ok(roots)
}

fn resolve_allowed_existing_inner(
    raw: &str,
    roots: &[PathBuf],
    presented: &HashSet<String>,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Path cannot be empty".into());
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err("Presented file path must be absolute".into());
    }
    let canon = fs::canonicalize(path).map_err(|_| "File does not exist".to_string())?;
    let key = normalize_key(&canon);
    if !is_key_allowed(&key, roots, presented) {
        return Err("Access denied: path is outside allowed workspaces and presented files".into());
    }
    Ok(canon)
}

fn ensure_not_executable(raw: &str, canonical: &Path) -> Result<(), String> {
    if is_executable_path(Path::new(raw)) || is_executable_path(canonical) {
        let ext = canonical
            .extension()
            .or_else(|| Path::new(raw).extension())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        return Err(format!(
            "Refusing to launch executable file (.{ext}) via system handler"
        ));
    }
    Ok(())
}

fn check_presented_statuses_inner(
    paths: Vec<String>,
    roots: &[PathBuf],
    presented: &HashSet<String>,
) -> Vec<PresentedFileStatus> {
    paths
        .into_iter()
        .take(MAX_STATUS_PATHS)
        .map(|raw| {
            let trimmed = raw.trim();
            let path = Path::new(trimmed);
            if trimmed.is_empty() || !path.is_absolute() {
                return PresentedFileStatus {
                    path: raw,
                    exists: false,
                    size_bytes: None,
                    mtime_ms: None,
                };
            }
            let Ok(canon) = fs::canonicalize(path) else {
                return PresentedFileStatus {
                    path: raw,
                    exists: false,
                    size_bytes: None,
                    mtime_ms: None,
                };
            };
            let key = normalize_key(&canon);
            if !is_key_allowed(&key, roots, presented) {
                return PresentedFileStatus {
                    path: raw,
                    exists: false,
                    size_bytes: None,
                    mtime_ms: None,
                };
            }
            match fs::metadata(&canon) {
                Ok(meta) if meta.is_file() => PresentedFileStatus {
                    path: raw,
                    exists: true,
                    size_bytes: Some(meta.len()),
                    mtime_ms: mtime_ms(&meta),
                },
                _ => PresentedFileStatus {
                    path: raw,
                    exists: false,
                    size_bytes: None,
                    mtime_ms: None,
                },
            }
        })
        .collect()
}

/// Opens the native file manager with `path` selected.
#[tauri::command]
pub async fn reveal_presented_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let roots = collect_allowed_roots(&state)?;
    let presented = state.presented_keys();
    let target = tauri::async_runtime::spawn_blocking(move || {
        resolve_allowed_existing_inner(&path, &roots, &presented)
    })
    .await
    .map_err(|e| e.to_string())??;

    let display = PathBuf::from(canonical_plain(&target));
    app.opener()
        .reveal_item_in_dir(display)
        .map_err(|e| e.to_string())
}

/// Opens a non-executable presented file in the OS default application.
#[tauri::command]
pub async fn open_presented_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let roots = collect_allowed_roots(&state)?;
    let presented = state.presented_keys();
    let raw_for_check = path.clone();
    let target = tauri::async_runtime::spawn_blocking(move || {
        let canon = resolve_allowed_existing_inner(&raw_for_check, &roots, &presented)?;
        ensure_not_executable(&raw_for_check, &canon)?;
        if !canon.is_file() {
            return Err("Path must name a regular file".into());
        }
        Ok::<_, String>(canon)
    })
    .await
    .map_err(|e| e.to_string())??;

    let display = canonical_plain(&target);
    app.opener()
        .open_path(display, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Opens a native Save As dialog and copies the validated presented file there.
#[tauri::command]
pub async fn save_presented_file_as(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    title: Option<String>,
) -> Result<bool, String> {
    let roots = collect_allowed_roots(&state)?;
    let presented = state.presented_keys();
    let source = tauri::async_runtime::spawn_blocking(move || {
        let canon = resolve_allowed_existing_inner(&path, &roots, &presented)?;
        if !canon.is_file() {
            return Err("Path must name a regular file".into());
        }
        Ok::<_, String>(canon)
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
        crate::save_copy_to(&source, &destination).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}

/// Batch-checks existence, size, and modification timestamp for presented cards.
#[tauri::command]
pub async fn check_presented_files_status(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<PresentedFileStatus>, String> {
    let roots = collect_allowed_roots(&state)?;
    let presented = state.presented_keys();
    tauri::async_runtime::spawn_blocking(move || {
        check_presented_statuses_inner(paths, &roots, &presented)
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_permits_workspace_and_presented_paths_and_blocks_others() {
        let base = tempfile::tempdir().unwrap();
        let ws = base.path().join("workspace");
        let sibling = base.path().join("workspace2");
        let outside = base.path().join("outside");
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let ws_file = ws.join("report.docx");
        let sibling_file = sibling.join("other.docx");
        let presented_ext = outside.join("shared.pdf");
        let secret_ext = outside.join("secret.txt");
        fs::write(&ws_file, b"ws").unwrap();
        fs::write(&sibling_file, b"sib").unwrap();
        fs::write(&presented_ext, b"pdf").unwrap();
        fs::write(&secret_ext, b"nope").unwrap();

        let roots = vec![fs::canonicalize(&ws).unwrap()];
        let mut presented = HashSet::new();
        presented.insert(normalize_key(&fs::canonicalize(&presented_ext).unwrap()));

        assert!(resolve_allowed_existing_inner(ws_file.to_str().unwrap(), &roots, &presented).is_ok());
        assert!(
            resolve_allowed_existing_inner(presented_ext.to_str().unwrap(), &roots, &presented)
                .is_ok()
        );
        // Prefix boundary check: workspace2 must not match workspace.
        assert!(
            resolve_allowed_existing_inner(sibling_file.to_str().unwrap(), &roots, &presented)
                .is_err()
        );
        assert!(
            resolve_allowed_existing_inner(secret_ext.to_str().unwrap(), &roots, &presented)
                .is_err()
        );
        // Relative paths are always rejected.
        assert!(resolve_allowed_existing_inner("report.docx", &roots, &presented).is_err());

        // Symlink inside workspace escaping to an unauthorized file must fail.
        let escape_link = ws.join("escape.txt");
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&secret_ext, &escape_link);
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret_ext, &escape_link);
        if linked.is_ok() {
            assert!(
                resolve_allowed_existing_inner(escape_link.to_str().unwrap(), &roots, &presented)
                    .is_err()
            );
        }
    }

    #[test]
    fn open_guard_blocks_all_executable_extensions_and_symlink_targets() {
        for ext in yaca_core::sent::EXECUTABLE_EXTENSIONS {
            let raw = format!("C:/work/payload.{ext}");
            assert!(
                ensure_not_executable(&raw, Path::new(&raw)).is_err(),
                "{ext} must be blocked"
            );
            let upper = format!("C:/work/payload.{}", ext.to_ascii_uppercase());
            assert!(
                ensure_not_executable(&upper, Path::new(&upper)).is_err(),
                "{ext} uppercase must be blocked"
            );
        }
        // Safe name pointing to executable canonical target must still be blocked.
        assert!(
            ensure_not_executable("C:/work/report.pdf", Path::new("C:/work/real.exe")).is_err()
        );
        // Safe non-executable files pass.
        assert!(
            ensure_not_executable("C:/work/report.docx", Path::new("C:/work/report.docx")).is_ok()
        );
    }

    #[test]
    fn check_status_reports_existing_deleted_and_disallowed_paths() {
        let base = tempfile::tempdir().unwrap();
        let ws = base.path().join("workspace");
        let outside = base.path().join("outside");
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let existing = ws.join("ok.png");
        let deleted = ws.join("gone.png");
        let dir_entry = ws.join("folder");
        let secret = outside.join("secret.txt");
        fs::write(&existing, b"123456").unwrap();
        fs::create_dir_all(&dir_entry).unwrap();
        fs::write(&secret, b"hidden").unwrap();

        let roots = vec![fs::canonicalize(&ws).unwrap()];
        let presented = HashSet::new();

        let statuses = check_presented_statuses_inner(
            vec![
                existing.to_string_lossy().into_owned(),
                deleted.to_string_lossy().into_owned(),
                dir_entry.to_string_lossy().into_owned(),
                secret.to_string_lossy().into_owned(),
                "relative.png".into(),
            ],
            &roots,
            &presented,
        );

        assert_eq!(statuses.len(), 5);
        assert!(statuses[0].exists);
        assert_eq!(statuses[0].size_bytes, Some(6));
        assert!(statuses[0].mtime_ms.is_some());

        for (offset, status) in statuses[1..5].iter().enumerate() {
            let idx = offset + 1;
            assert!(!status.exists, "index {idx} should not exist");
            assert_eq!(status.size_bytes, None);
            assert_eq!(status.mtime_ms, None);
        }
    }
}
