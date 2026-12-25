//! Workspace file explorer, text preview, file management, and Git diff commands
//! for the dedicated Files side panel.
//!
//! Every path is strictly confined to the active session's working tree (or the
//! selected project root when no session is open). Symlinks escaping the root,
//! absolute paths, and parent-directory traversal are always rejected.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use tauri::State;
use yaca_core::change::view::{hunks, MAX_VIEW_LINES};
use yaca_core::change::{FileView, Hunk, LineKind};

use crate::state::AppState;
use crate::{chat, project_path};

/// Maximum bytes read into memory for text preview or git diff comparison.
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum filesystem entries visited during a single quick-open / filter search.
const MAX_SEARCH_VISITED: usize = 30_000;
/// Maximum hunk lines returned for a single git diff view.
const MAX_DIFF_LINES: usize = 10_000;

const SEARCH_SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".next",
    ".nuxt",
    ".svelte-kit",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
    ".gradle",
    ".idea",
    ".vs",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub is_symlink: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTextFile {
    pub path: String,
    pub lines: Vec<String>,
    pub total_lines: usize,
    pub size: u64,
    pub truncated: bool,
    pub is_binary: bool,
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GitStatusKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileStatus {
    pub path: String,
    pub status: GitStatusKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusReport {
    pub is_git_repo: bool,
    pub branch: Option<String>,
    pub entries: Vec<GitFileStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiff {
    pub path: String,
    pub status: Option<GitStatusKind>,
    pub hunks: Vec<Hunk>,
    pub added: usize,
    pub removed: usize,
    pub is_binary: bool,
    pub truncated: bool,
}

fn resolve_root(
    state: &State<'_, AppState>,
    project: &str,
    session: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(session_id) = session {
        if let Ok(handle) = chat(state, session_id) {
            return Ok(handle.workspace_root());
        }
    }
    crate::allowed_project_for_state(state, &project_path(project)?)
}

/// Validates a relative path component-by-component without requiring it to exist yet.
fn normalize_relative(path: &str, allow_empty: bool) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "." {
        return if allow_empty {
            Ok(PathBuf::new())
        } else {
            Err("Path cannot be empty".into())
        };
    }

    let mut clean = PathBuf::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                if part.is_empty() {
                    continue;
                }
                clean.push(part);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Path must stay inside the project".into());
            }
        }
    }

    if !allow_empty && clean.as_os_str().is_empty() {
        return Err("Path cannot be empty".into());
    }
    Ok(clean)
}

fn to_slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn strip_verbatim(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    }
}

fn resolve_existing_in_root(root: &Path, rel: &str, allow_root: bool) -> Result<PathBuf, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let clean = normalize_relative(rel, allow_root)?;
    let target = if clean.as_os_str().is_empty() {
        canon_root.clone()
    } else {
        fs::canonicalize(canon_root.join(&clean)).map_err(|e| e.to_string())?
    };
    if !target.starts_with(&canon_root) {
        return Err("Path escapes the project".into());
    }
    Ok(target)
}

/// Resolves a target path for creation (target itself must not exist; deepest existing ancestor must stay inside root).
fn resolve_new_in_root(root: &Path, rel: &str) -> Result<(PathBuf, String), String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let clean = normalize_relative(rel, false)?;
    if is_protected_git_path(&clean) {
        return Err("Cannot modify files inside .git".into());
    }
    let joined = canon_root.join(&clean);
    if joined.exists() || joined.symlink_metadata().is_ok() {
        return Err("An item with this name already exists".into());
    }
    // Verify the deepest existing ancestor does not escape root via a symlink.
    let mut probe = joined.parent();
    while let Some(ancestor) = probe {
        if ancestor.exists() {
            let canon_ancestor = fs::canonicalize(ancestor).map_err(|e| e.to_string())?;
            if !canon_ancestor.starts_with(&canon_root) {
                return Err("Path escapes the project".into());
            }
            break;
        }
        probe = ancestor.parent();
    }
    Ok((joined, to_slash(&clean)))
}

fn is_protected_git_path(rel: &Path) -> bool {
    matches!(rel.components().next(), Some(Component::Normal(first)) if first == ".git")
}

fn git_command(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(strip_verbatim(root));
    // Prevent git from prompting interactively or altering output with user pager settings.
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn list_dir_inner(root: &Path, dir: &str) -> Result<Vec<DirEntry>, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let target = resolve_existing_in_root(&canon_root, dir, true)?;
    if !target.is_dir() {
        return Err("Not a directory".into());
    }
    let prefix = normalize_relative(dir, true)?;
    let read_dir = fs::read_dir(&target).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for item in read_dir {
        let Ok(entry) = item else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() {
            continue;
        }
        let Ok(sym_meta) = entry.metadata() else {
            continue;
        };
        let is_symlink = entry
            .file_type()
            .map(|ft| ft.is_symlink())
            .unwrap_or(false);
        let is_dir = sym_meta.is_dir();
        let size = if is_dir { 0 } else { sym_meta.len() };
        let rel_path = if prefix.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            prefix.join(&name)
        };
        entries.push(DirEntry {
            name,
            path: to_slash(&rel_path),
            is_dir,
            size,
            is_symlink,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn search_files_inner(root: &Path, query: &str, limit: usize) -> Result<Vec<String>, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let needle = query.trim().to_lowercase();
    let max_results = limit.clamp(1, 500);
    let mut stack = vec![(canon_root.clone(), PathBuf::new())];
    let mut visited = 0usize;
    let mut exact_name = Vec::new();
    let mut path_match = Vec::new();

    while let Some((abs_dir, rel_dir)) = stack.pop() {
        if visited >= MAX_SEARCH_VISITED {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&abs_dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for item in read_dir {
            if visited >= MAX_SEARCH_VISITED {
                break;
            }
            let Ok(entry) = item else { continue };
            visited += 1;
            let Ok(ft) = entry.file_type() else { continue };
            // Never follow symlinks while walking to avoid loops and root escapes.
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if SEARCH_SKIP_DIRS.iter().any(|skip| *skip == name) {
                    continue;
                }
                subdirs.push((entry.path(), rel_dir.join(&name)));
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let rel_path = to_slash(&rel_dir.join(&name));
            if needle.is_empty() {
                exact_name.push(rel_path);
                if exact_name.len() >= max_results {
                    return Ok(exact_name);
                }
                continue;
            }
            let name_lower = name.to_lowercase();
            let path_lower = rel_path.to_lowercase();
            if name_lower.contains(&needle) {
                exact_name.push(rel_path);
            } else if path_lower.contains(&needle) || fuzzy_subsequence(&needle, &path_lower) {
                path_match.push(rel_path);
            }
        }
        subdirs.sort_by(|a, b| b.1.cmp(&a.1));
        stack.extend(subdirs);
    }

    exact_name.sort();
    path_match.sort();
    exact_name.extend(path_match);
    exact_name.truncate(max_results);
    Ok(exact_name)
}

fn fuzzy_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = needle.chars();
    let Some(mut wanted) = chars.next() else {
        return true;
    };
    for ch in haystack.chars() {
        if ch == wanted {
            match chars.next() {
                Some(next) => wanted = next,
                None => return true,
            }
        }
    }
    false
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(8192)];
    sample.contains(&0)
}

fn read_text_file_inner(root: &Path, rel: &str) -> Result<WorkspaceTextFile, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let clean = normalize_relative(rel, false)?;
    let normalized = to_slash(&clean);
    let candidate = canon_root.join(&clean);
    if !candidate.exists() {
        return Ok(WorkspaceTextFile {
            path: normalized,
            lines: Vec::new(),
            total_lines: 0,
            size: 0,
            truncated: false,
            is_binary: false,
            deleted: true,
        });
    }
    let target = fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
    if !target.starts_with(&canon_root) {
        return Err("Path escapes the project".into());
    }
    let meta = fs::metadata(&target).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    let size = meta.len();
    let mut file = fs::File::open(&target).map_err(|e| e.to_string())?;
    let read_cap = (size as usize).min(MAX_TEXT_BYTES + 1);
    let mut buf = Vec::with_capacity(read_cap);
    file.by_ref()
        .take((MAX_TEXT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;

    let byte_truncated = buf.len() > MAX_TEXT_BYTES;
    if byte_truncated {
        buf.truncate(MAX_TEXT_BYTES);
    }
    if looks_binary(&buf) {
        return Ok(WorkspaceTextFile {
            path: normalized,
            lines: Vec::new(),
            total_lines: 0,
            size,
            truncated: false,
            is_binary: true,
            deleted: false,
        });
    }
    let text = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) if byte_truncated => {
            // A byte cap may cut a multi-byte UTF-8 sequence at the tail.
            let valid_up_to = err.utf8_error().valid_up_to();
            let mut bytes = err.into_bytes();
            bytes.truncate(valid_up_to);
            String::from_utf8(bytes).map_err(|_| "Binary or non-UTF-8 file".to_string())?
        }
        Err(_) => {
            return Ok(WorkspaceTextFile {
                path: normalized,
                lines: Vec::new(),
                total_lines: 0,
                size,
                truncated: false,
                is_binary: true,
                deleted: false,
            });
        }
    };

    let mut lines = Vec::new();
    let mut line_truncated = false;
    for raw_line in text.split('\n') {
        if lines.len() >= MAX_VIEW_LINES {
            line_truncated = true;
            break;
        }
        lines.push(raw_line.trim_end_matches('\r').to_owned());
    }
    // Preserve trailing empty line only when the file is empty? Actually a standard
    // newline-terminated file has a trailing "" after split('\n'); drop that phantom line
    // unless the file itself is empty.
    if text.ends_with('\n') && !line_truncated {
        lines.pop();
    }
    let total_lines = lines.len();
    Ok(WorkspaceTextFile {
        path: normalized,
        lines,
        total_lines,
        size,
        truncated: byte_truncated || line_truncated,
        is_binary: false,
        deleted: false,
    })
}

fn parse_git_status_code(x: u8, y: u8) -> Option<GitStatusKind> {
    if x == b'?' && y == b'?' {
        return Some(GitStatusKind::Untracked);
    }
    if x == b'!' && y == b'!' {
        return None;
    }
    if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
        return Some(GitStatusKind::Conflicted);
    }
    if x == b'R' || y == b'R' {
        return Some(GitStatusKind::Renamed);
    }
    if x == b'D' || y == b'D' {
        return Some(GitStatusKind::Deleted);
    }
    if x == b'A' || y == b'A' {
        return Some(GitStatusKind::Added);
    }
    if x == b'M' || y == b'M' || x == b'T' || y == b'T' || x == b'C' || y == b'C' {
        return Some(GitStatusKind::Modified);
    }
    None
}

fn git_status_inner(root: &Path) -> GitStatusReport {
    let check = git_command(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output();
    let Ok(out) = check else {
        return GitStatusReport {
            is_git_repo: false,
            branch: None,
            entries: Vec::new(),
        };
    };
    if !out.status.success() || String::from_utf8_lossy(&out.stdout).trim() != "true" {
        return GitStatusReport {
            is_git_repo: false,
            branch: None,
            entries: Vec::new(),
        };
    }

    let branch = git_command(root)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());

    // Prefix relative to the git repository root when `root` is a subdirectory.
    let prefix = git_command(root)
        .args(["rev-parse", "--show-prefix"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();

    let status_out = git_command(root)
        .args(["status", "--porcelain=v1", "-uall", "-z", "."])
        .output();
    let Ok(status_out) = status_out else {
        return GitStatusReport {
            is_git_repo: true,
            branch,
            entries: Vec::new(),
        };
    };
    if !status_out.status.success() {
        return GitStatusReport {
            is_git_repo: true,
            branch,
            entries: Vec::new(),
        };
    }

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let raw = status_out.stdout;
    let mut parts = raw.split(|b| *b == 0);
    while let Some(record) = parts.next() {
        if record.len() < 4 {
            continue;
        }
        let x = record[0];
        let y = record[1];
        if record[2] != b' ' {
            continue;
        }
        let path_bytes = &record[3..];
        // Rename/copy records in `-z` format emit a second NUL-terminated path (the original path).
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            let _ = parts.next();
        }
        let Some(kind) = parse_git_status_code(x, y) else {
            continue;
        };
        let repo_path = String::from_utf8_lossy(path_bytes).replace('\\', "/");
        let rel = if !prefix.is_empty() {
            match repo_path.strip_prefix(&prefix) {
                Some(stripped) => stripped.to_owned(),
                None => continue,
            }
        } else {
            repo_path
        };
        if rel.is_empty() || !seen.insert(rel.clone()) {
            continue;
        }
        entries.push(GitFileStatus {
            path: rel,
            status: kind,
        });
    }

    GitStatusReport {
        is_git_repo: true,
        branch,
        entries,
    }
}

fn git_diff_inner(root: &Path, rel: &str) -> Result<GitFileDiff, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let clean = normalize_relative(rel, false)?;
    let normalized = to_slash(&clean);

    // Resolve git-root-relative path for `git show HEAD:<path>`.
    let prefix = git_command(&canon_root)
        .args(["rev-parse", "--show-prefix"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let repo_rel = format!("{prefix}{normalized}");

    let head_out = git_command(&canon_root)
        .args(["show", &format!("HEAD:{repo_rel}")])
        .output()
        .ok();
    let head_bytes = head_out
        .filter(|o| o.status.success())
        .map(|o| o.stdout);

    let disk_path = canon_root.join(&clean);
    let disk_bytes = if disk_path.exists() {
        let target = fs::canonicalize(&disk_path).map_err(|e| e.to_string())?;
        if !target.starts_with(&canon_root) {
            return Err("Path escapes the project".into());
        }
        if !target.is_file() {
            return Err("Not a regular file".into());
        }
        let f = fs::File::open(&target).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        f.take((MAX_TEXT_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        Some(buf)
    } else {
        None
    };

    let status = match (&head_bytes, &disk_bytes) {
        (None, Some(_)) => Some(GitStatusKind::Untracked),
        (Some(_), None) => Some(GitStatusKind::Deleted),
        (Some(before), Some(after)) if before != after => Some(GitStatusKind::Modified),
        _ => None,
    };

    if head_bytes.as_deref().is_some_and(looks_binary)
        || disk_bytes.as_deref().is_some_and(looks_binary)
    {
        return Ok(GitFileDiff {
            path: normalized,
            status,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
            is_binary: true,
            truncated: false,
        });
    }

    let mut truncated = false;
    let decode = |opt: Option<Vec<u8>>, truncated: &mut bool| -> Result<String, ()> {
        let Some(mut bytes) = opt else {
            return Ok(String::new());
        };
        if bytes.len() > MAX_TEXT_BYTES {
            bytes.truncate(MAX_TEXT_BYTES);
            *truncated = true;
        }
        match String::from_utf8(bytes) {
            Ok(s) => Ok(s),
            Err(err) if *truncated => {
                let valid = err.utf8_error().valid_up_to();
                let mut b = err.into_bytes();
                b.truncate(valid);
                String::from_utf8(b).map_err(|_| ())
            }
            Err(_) => Err(()),
        }
    };

    let Ok(before_text) = decode(head_bytes, &mut truncated) else {
        return Ok(GitFileDiff {
            path: normalized,
            status,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
            is_binary: true,
            truncated: false,
        });
    };
    let Ok(after_text) = decode(disk_bytes, &mut truncated) else {
        return Ok(GitFileDiff {
            path: normalized,
            status,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
            is_binary: true,
            truncated: false,
        });
    };

    if before_text == after_text {
        return Ok(GitFileDiff {
            path: normalized,
            status: None,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
            is_binary: false,
            truncated,
        });
    }

    let all_hunks = hunks(&before_text, &after_text);
    let mut kept = Vec::new();
    let mut total_lines = 0usize;
    let mut added = 0usize;
    let mut removed = 0usize;
    for hunk in all_hunks {
        if total_lines + hunk.lines.len() > MAX_DIFF_LINES && !kept.is_empty() {
            truncated = true;
            break;
        }
        for line in &hunk.lines {
            match line.kind {
                LineKind::Add => added += 1,
                LineKind::Del => removed += 1,
                LineKind::Context => {}
            }
        }
        total_lines += hunk.lines.len();
        kept.push(hunk);
    }

    Ok(GitFileDiff {
        path: normalized,
        status,
        hunks: kept,
        added,
        removed,
        is_binary: false,
        truncated,
    })
}

fn create_file_inner(root: &Path, rel: &str) -> Result<String, String> {
    let (target, normalized) = resolve_new_in_root(root, rel)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| e.to_string())?;
    Ok(normalized)
}

fn create_dir_inner(root: &Path, rel: &str) -> Result<String, String> {
    let (target, normalized) = resolve_new_in_root(root, rel)?;
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    Ok(normalized)
}

fn rename_inner(root: &Path, from: &str, to: &str) -> Result<String, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let from_clean = normalize_relative(from, false)?;
    if is_protected_git_path(&from_clean) {
        return Err("Cannot rename files inside .git".into());
    }
    let source = resolve_existing_in_root(&canon_root, from, false)?;
    if source == canon_root {
        return Err("Cannot rename the project root".into());
    }
    let (dest, normalized) = resolve_new_in_root(&canon_root, to)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::rename(&source, &dest).map_err(|e| e.to_string())?;
    Ok(normalized)
}

fn delete_inner(root: &Path, rel: &str) -> Result<(), String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let clean = normalize_relative(rel, false)?;
    if is_protected_git_path(&clean) {
        return Err("Cannot delete files inside .git".into());
    }
    let candidate = canon_root.join(&clean);
    let meta = fs::symlink_metadata(&candidate).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        // Check parent stays in root, then remove symlink itself without following it.
        if let Some(parent) = candidate.parent() {
            let canon_parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
            if !canon_parent.starts_with(&canon_root) {
                return Err("Path escapes the project".into());
            }
        }
        if meta.is_dir() {
            fs::remove_dir(&candidate).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(&candidate).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let target = fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
    if target == canon_root || !target.starts_with(&canon_root) {
        return Err("Cannot delete outside the project".into());
    }
    if target.is_dir() {
        fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        fs::remove_file(&target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn fs_list_dir(
    state: State<'_, AppState>,
    project: String,
    dir: String,
    session: Option<String>,
) -> Result<Vec<DirEntry>, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || list_dir_inner(&root, &dir))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_search_files(
    state: State<'_, AppState>,
    project: String,
    query: String,
    limit: Option<usize>,
    session: Option<String>,
) -> Result<Vec<String>, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    let limit = limit.unwrap_or(100);
    tauri::async_runtime::spawn_blocking(move || search_files_inner(&root, &query, limit))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_read_file(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<WorkspaceTextFile, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || read_text_file_inner(&root, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_git_status(
    state: State<'_, AppState>,
    project: String,
    session: Option<String>,
) -> Result<GitStatusReport, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || git_status_inner(&root))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn fs_git_diff(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<GitFileDiff, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || git_diff_inner(&root, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn fs_session_diff(
    state: State<'_, AppState>,
    session: String,
    path: String,
) -> Option<FileView> {
    chat(&state, &session).ok()?.session_file_view(&path)
}

#[tauri::command]
pub async fn fs_create_file(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<String, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || create_file_inner(&root, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_create_dir(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<String, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || create_dir_inner(&root, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_rename(
    state: State<'_, AppState>,
    project: String,
    from: String,
    to: String,
    session: Option<String>,
) -> Result<String, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || rename_inner(&root, &from, &to))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_delete(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<(), String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || delete_inner(&root, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_full_path(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<String, String> {
    let root = resolve_root(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        let canon_root = fs::canonicalize(&root).map_err(|e| e.to_string())?;
        let clean = normalize_relative(&path, true)?;
        let full = if clean.as_os_str().is_empty() {
            canon_root
        } else {
            let joined = canon_root.join(&clean);
            if joined.exists() {
                let canon = fs::canonicalize(&joined).map_err(|e| e.to_string())?;
                if !canon.starts_with(&canon_root) {
                    return Err("Path escapes the project".into());
                }
                canon
            } else {
                joined
            }
        };
        Ok(strip_verbatim(&full))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_reveal_in_explorer(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let root = resolve_root(&state, &project, session.as_deref())?;
    let target = tauri::async_runtime::spawn_blocking(move || {
        resolve_existing_in_root(&root, &path, true)
    })
    .await
    .map_err(|e| e.to_string())??;

    let display = PathBuf::from(strip_verbatim(&target));
    app.opener()
        .reveal_item_in_dir(display)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_sorts_and_confines_directories() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("proj");
        fs::create_dir_all(root.join("zeta")).unwrap();
        fs::create_dir_all(root.join("Alpha")).unwrap();
        fs::write(root.join("b.txt"), "hello").unwrap();
        fs::write(root.join("A.txt"), "world").unwrap();

        let entries = list_dir_inner(&root, "").unwrap();
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "zeta", "A.txt", "b.txt"]);
        assert!(entries[0].is_dir);
        assert!(!entries[2].is_dir);

        assert!(list_dir_inner(&root, "../").is_err());
        assert!(list_dir_inner(&root, "/etc").is_err());
    }

    #[test]
    fn creates_renames_reads_and_deletes_safely() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("proj");
        fs::create_dir_all(&root).unwrap();

        assert_eq!(create_dir_inner(&root, "src/ui").unwrap(), "src/ui");
        assert_eq!(
            create_file_inner(&root, "src/ui/demo.ts").unwrap(),
            "src/ui/demo.ts"
        );
        assert!(create_file_inner(&root, "src/ui/demo.ts").is_err());
        assert!(create_file_inner(&root, "../escape.ts").is_err());
        assert!(create_file_inner(&root, ".git/config").is_err());

        fs::write(root.join("src/ui/demo.ts"), "line1\nline2\n").unwrap();
        let read = read_text_file_inner(&root, "src/ui/demo.ts").unwrap();
        assert_eq!(read.lines, vec!["line1", "line2"]);
        assert!(!read.is_binary);
        assert!(!read.deleted);

        assert_eq!(
            rename_inner(&root, "src/ui/demo.ts", "src/ui/renamed.ts").unwrap(),
            "src/ui/renamed.ts"
        );
        assert!(read_text_file_inner(&root, "src/ui/demo.ts").unwrap().deleted);

        let hits = search_files_inner(&root, "ren", 20).unwrap();
        assert_eq!(hits, vec!["src/ui/renamed.ts"]);

        delete_inner(&root, "src/ui/renamed.ts").unwrap();
        assert!(!root.join("src/ui/renamed.ts").exists());
        assert!(delete_inner(&root, "").is_err());
    }

    #[test]
    fn detects_binary_files_on_read() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("proj");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("bin.dat"), b"\x89PNG\r\n\x1a\n\x00\x00").unwrap();
        let read = read_text_file_inner(&root, "bin.dat").unwrap();
        assert!(read.is_binary);
        assert!(read.lines.is_empty());
    }

    #[test]
    fn git_status_and_diff_work_in_real_repo() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("repo");
        fs::create_dir_all(&root).unwrap();

        let non_git = git_status_inner(&root);
        assert!(!non_git.is_git_repo);

        let run = |args: &[&str]| {
            let status = git_command(&root).args(args).output().unwrap();
            assert!(
                status.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&status.stderr)
            );
        };
        run(&["init"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        fs::write(root.join("hello.txt"), "one\ntwo\nthree\n").unwrap();
        run(&["add", "hello.txt"]);
        run(&["commit", "-m", "init"]);

        fs::write(root.join("hello.txt"), "one\nTWO\nthree\nfour\n").unwrap();
        fs::write(root.join("new.txt"), "brand new\n").unwrap();

        let report = git_status_inner(&root);
        assert!(report.is_git_repo);
        assert!(report
            .entries
            .iter()
            .any(|e| e.path == "hello.txt" && e.status == GitStatusKind::Modified));
        assert!(report
            .entries
            .iter()
            .any(|e| e.path == "new.txt" && e.status == GitStatusKind::Untracked));

        let diff = git_diff_inner(&root, "hello.txt").unwrap();
        assert_eq!(diff.status, Some(GitStatusKind::Modified));
        assert_eq!(diff.added, 2);
        assert_eq!(diff.removed, 1);
        assert!(!diff.hunks.is_empty());

        let new_diff = git_diff_inner(&root, "new.txt").unwrap();
        assert_eq!(new_diff.status, Some(GitStatusKind::Untracked));
        assert_eq!(new_diff.added, 1);
        assert_eq!(new_diff.removed, 0);
    }
}
