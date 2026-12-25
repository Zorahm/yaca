//! Discovering `SKILL.md` packages in a cloned repository or local directory,
//! matching the `vercel-labs/skills` (`npx skills add`) discovery layout.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::skills::catalog::FILE;
use crate::skills::frontmatter;

const MAX_DEPTH: usize = 5;
const PRIORITY_DIRS: [&str; 5] = [
    "skills",
    ".agents/skills",
    ".claude/skills",
    ".yaca/skills",
    ".codex/skills",
];
const SKIP_DIRS: [&str; 10] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    "vendor",
];

/// A skill discovered inside a fetched source directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredSkill {
    pub name: String,
    pub description: String,
    /// Relative path inside the fetched root (`"."` when the root itself is the skill).
    pub rel_path: String,
    pub files_count: u32,
    pub internal: bool,
}

/// Discovers every valid `SKILL.md` package under `root` (canonical or not).
///
/// Order: root `SKILL.md`, standard skill directories (`skills/`,
/// `.agents/skills/`, `.claude/skills/`, `.yaca/skills/`, `.codex/skills/`),
/// then bounded recursive search up to depth [`MAX_DEPTH`].
pub fn discover(root: &Path, include_internal: bool) -> Vec<DiscoveredSkill> {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return Vec::new();
    };
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut out: Vec<DiscoveredSkill> = Vec::new();

    let mut try_dir = |dir: &Path| {
        if !dir.join(FILE).is_file() {
            return;
        }
        let Ok(canon_dir) = std::fs::canonicalize(dir) else {
            return;
        };
        if !canon_dir.starts_with(&canon_root) || !seen_dirs.insert(canon_dir.clone()) {
            return;
        }
        let Some(skill) = read_skill(&canon_root, &canon_dir) else {
            return;
        };
        if skill.internal && !include_internal {
            return;
        }
        if seen_names.insert(skill.name.clone()) {
            out.push(skill);
        }
    };

    // 1. Direct root `SKILL.md`
    try_dir(&canon_root);

    // 2. Priority skill containers
    for rel in PRIORITY_DIRS {
        let container = canon_root.join(rel);
        if !container.is_dir() {
            continue;
        }
        try_dir(&container);
        if let Ok(read) = std::fs::read_dir(&container) {
            let mut children: Vec<PathBuf> = read
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            children.sort();
            for child in children {
                try_dir(&child);
            }
        }
    }

    // 3. Bounded recursive fallback
    let mut candidates = Vec::new();
    walk(&canon_root, 0, &mut candidates);
    candidates.sort();
    for dir in candidates {
        try_dir(&dir);
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if SKIP_DIRS.contains(&name_str.as_ref()) || name_str.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let path = entry.path();
        if path.join(FILE).is_file() {
            out.push(path);
        } else {
            walk(&path, depth + 1, out);
        }
    }
}

fn read_skill(root: &Path, dir: &Path) -> Option<DiscoveredSkill> {
    let file = dir.join(FILE);
    let text = std::fs::read_to_string(&file).ok()?;
    let (header, _) = frontmatter::parse(&text).ok()?;
    let dir_name = dir.file_name()?.to_str()?;
    let name = header.name.unwrap_or_else(|| dir_name.to_string());
    if !is_installable_skill_name(&name) {
        return None;
    }
    let description = header
        .description
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    if description.is_empty() {
        return None;
    }
    let rel_path = match dir.strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => ".".to_string(),
    };
    let files_count = count_files(dir, 0);
    Some(DiscoveredSkill {
        name,
        description,
        rel_path,
        files_count,
        internal: header.internal,
    })
}

pub(crate) fn is_installable_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn count_files(dir: &Path, depth: usize) -> u32 {
    if depth > 6 {
        return 0;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u32;
    for entry in read.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str == "node_modules" || name_str == "__pycache__" {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_file() {
            total = total.saturating_add(1);
        } else if kind.is_dir() {
            total = total.saturating_add(count_files(&entry.path(), depth + 1));
        }
    }
    total
}
