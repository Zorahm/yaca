//! Well-known Agent Skills discovery (`/.well-known/agent-skills/index.json`
//! and `/.well-known/skills/index.json`).

use std::path::{Component, Path};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::discover::is_installable_skill_name;
use crate::plugin::install::http;
use crate::skills::catalog::FILE;

const MAX_INDEX_BYTES: usize = 512 * 1024;
const MAX_SKILL_FILE_BYTES: usize = 512 * 1024;
const MAX_FILES_PER_SKILL: usize = 50;
const MAX_SKILLS: usize = 100;

/// Fetches a well-known skills index from `base_url` and writes every skill
/// directory under `dest_dir/<name>/...`.
pub fn fetch(base_url: &str, dest_dir: &Path) -> Result<String, String> {
    let base = base_url.trim_end_matches('/');
    http::check_http_url(base)?;

    let (index_url, index_base, text) = fetch_index(base)?;
    let doc: Value = serde_json::from_str(&text)
        .map_err(|e| format!("well-known index at {index_url} is not JSON: {e}"))?;
    let Some(list) = doc.get("skills").and_then(Value::as_array) else {
        return Err(format!("well-known index at {index_url} has no skills array"));
    };
    if list.is_empty() {
        return Err(format!("well-known index at {index_url} lists no skills"));
    }

    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let mut fetched = 0usize;
    for entry in list.iter().take(MAX_SKILLS) {
        let Some(name) = entry.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !is_installable_skill_name(name) {
            continue;
        }
        let skill_dir = dest_dir.join(name);
        // Format A: Agent Skills Discovery (`type: "skill-md"`, `url`, optional `digest`)
        if let Some(url) = entry.get("url").and_then(Value::as_str) {
            let kind = entry
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("skill-md");
            if kind != "skill-md" {
                continue;
            }
            http::check_same_origin(&index_url, url)?;
            let bytes = http::get_bytes(url, MAX_SKILL_FILE_BYTES)?;
            if let Some(digest) = entry.get("digest").and_then(Value::as_str) {
                verify_digest(&bytes, digest, name)?;
            }
            std::fs::create_dir_all(&skill_dir).map_err(|e| e.to_string())?;
            std::fs::write(skill_dir.join(FILE), bytes)
                .map_err(|e| format!("cannot write {name}/{FILE}: {e}"))?;
            fetched += 1;
            continue;
        }

        // Format B: Vercel well-known skills (`files: ["SKILL.md", "references/..."]`)
        if let Some(files) = entry.get("files").and_then(Value::as_array) {
            let mut wrote_any = false;
            for rel in files.iter().filter_map(Value::as_str).take(MAX_FILES_PER_SKILL) {
                let rel_clean = rel.trim().trim_start_matches("./");
                if !is_safe_rel_path(rel_clean) {
                    continue;
                }
                let file_url = format!("{index_base}/{name}/{rel_clean}");
                let bytes = http::get_bytes(&file_url, MAX_SKILL_FILE_BYTES)?;
                let target = skill_dir.join(rel_clean);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&target, bytes)
                    .map_err(|e| format!("cannot write {name}/{rel_clean}: {e}"))?;
                wrote_any = true;
            }
            if wrote_any && skill_dir.join(FILE).is_file() {
                fetched += 1;
            }
        }
    }

    if fetched == 0 {
        return Err(format!("no downloadable skills found at {index_url}"));
    }
    Ok(index_url)
}

fn fetch_index(base: &str) -> Result<(String, String, String), String> {
    if base.to_ascii_lowercase().ends_with("/index.json") {
        let text = http::get_text(base, MAX_INDEX_BYTES)?;
        let parent = base.rsplit_once('/').map_or(base, |(p, _)| p).to_string();
        return Ok((base.to_string(), parent, text));
    }
    let candidates = [
        (
            format!("{base}/.well-known/agent-skills/index.json"),
            format!("{base}/.well-known/agent-skills"),
        ),
        (
            format!("{base}/.well-known/skills/index.json"),
            format!("{base}/.well-known/skills"),
        ),
    ];
    let mut last_err = String::new();
    for (url, index_base) in candidates {
        match http::get_text(&url, MAX_INDEX_BYTES) {
            Ok(text) => return Ok((url, index_base, text)),
            Err(e) => last_err = e,
        }
    }
    Err(format!(
        "no well-known skills index at {base} ({last_err})"
    ))
}

fn verify_digest(bytes: &[u8], expected: &str, name: &str) -> Result<(), String> {
    let Some(hex_expected) = expected.strip_prefix("sha256:") else {
        return Err(format!("skill «{name}»: unsupported digest «{expected}»"));
    };
    let digest = Sha256::digest(bytes);
    let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if !actual.eq_ignore_ascii_case(hex_expected.trim()) {
        return Err(format!(
            "skill «{name}»: sha256 digest mismatch (expected {hex_expected}, got {actual})"
        ));
    }
    Ok(())
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.contains('\\') {
        return false;
    }
    let path = Path::new(rel);
    !path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}
