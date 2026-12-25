//! Marketplaces: where they are, and what their `marketplace.json` says.
//!
//! The list a human sees is three lists in one, each name once:
//!
//! 1. their own, in `<config dir>/marketplaces.json`;
//! 2. the official one, `anthropics/claude-plugins-official`, there from the
//!    start as it is in Claude Code;
//! 3. the ones Claude Code knows (`~/.claude/plugins/known_marketplaces.json`).
//!
//! A built-in or borrowed one that the human removes is remembered as hidden.
//! Nothing is cloned until it is asked for: a list is names and addresses, and
//! the first look into a marketplace, or "update", is what fetches it, into
//! Yaca's own directory. Claude Code's clone is never read or written; it may be
//! weeks old.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::error::CoreError;
use crate::plugin::claude::is_namespace;
use crate::workspace::roots::plain;

pub const LIST_FILE: &str = "marketplaces.json";
pub const CLONES_DIR: &str = "marketplaces";
pub const MANIFEST: &str = ".claude-plugin/marketplace.json";
pub const AGENTS_MANIFEST: &str = ".agents/plugins/marketplace.json";
pub const ROOT_MANIFEST: &str = "marketplace.json";
pub const OFFICIAL: &str = "claude-plugins-official";
const OFFICIAL_REPO: &str = "anthropics/claude-plugins-official";

/// Returns the first recognized marketplace manifest file under `dir`.
pub fn manifest_path(dir: &Path) -> Option<PathBuf> {
    [MANIFEST, AGENTS_MANIFEST, ROOT_MANIFEST]
        .iter()
        .map(|rel| dir.join(rel))
        .find(|p| p.is_file())
}

/// Where a marketplace is fetched from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "camelCase")]
pub enum MarketplaceSource {
    Github {
        repo: String,
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    Git {
        url: String,
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// A direct HTTP/HTTPS URL serving a `marketplace.json` document.
    Url { url: String },
    /// Read where it is, never copied.
    Directory { path: PathBuf },
}

impl MarketplaceSource {
    /// What a human typed: a folder that exists, `owner/repo` (optional `#ref`),
    /// a direct JSON marketplace URL, or a git address.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        let path = Path::new(raw);
        if path.is_dir() {
            let path = std::fs::canonicalize(path).map_err(|e| format!("{raw}: {e}"))?;
            return Ok(MarketplaceSource::Directory { path });
        }
        let lower = raw.to_ascii_lowercase();
        if raw.starts_with('-')
            || raw.starts_with("\\\\")
            || raw.starts_with("//")
            || lower.starts_with("ext::")
            || lower.starts_with("fd::")
        {
            return Err(format!("invalid git address «{raw}»"));
        }
        if let Some(after_file) = lower.strip_prefix("file://") {
            if !after_file.starts_with('/') {
                let auth = after_file.split('/').next().unwrap_or_default();
                if !auth.eq_ignore_ascii_case("localhost") {
                    return Err(format!("remote file:// UNC address is not supported: «{raw}»"));
                }
            }
        }
        if (lower.starts_with("https://") || lower.starts_with("http://")) && is_json_url(&lower) {
            super::http::check_http_url(raw)?;
            return Ok(MarketplaceSource::Url {
                url: raw.to_string(),
            });
        }
        if raw.contains("://") || raw.starts_with("git@") || raw.ends_with(".git") {
            return Ok(MarketplaceSource::Git {
                url: raw.to_string(),
                reference: None,
            });
        }
        let (repo_part, reference) = match raw.split_once('#') {
            Some((r, ref_name)) if !ref_name.trim().is_empty() => {
                (r.trim(), Some(ref_name.trim().to_string()))
            }
            _ => (raw, None),
        };
        if is_github_shorthand(repo_part) {
            return Ok(MarketplaceSource::Github {
                repo: repo_part.to_string(),
                reference,
            });
        }
        Err(format!(
            "«{raw}» is neither a folder, nor owner/repo, nor a git address"
        ))
    }

    pub(super) fn url(&self) -> Option<String> {
        match self {
            MarketplaceSource::Github { repo, .. } => {
                Some(format!("https://github.com/{repo}.git"))
            }
            MarketplaceSource::Git { url, .. } => Some(url.clone()),
            MarketplaceSource::Url { .. } | MarketplaceSource::Directory { .. } => None,
        }
    }

    pub(super) fn json_url(&self) -> Option<&str> {
        match self {
            MarketplaceSource::Url { url } => Some(url.as_str()),
            _ => None,
        }
    }

    pub(super) fn reference(&self) -> Option<&str> {
        match self {
            MarketplaceSource::Github { reference, .. }
            | MarketplaceSource::Git { reference, .. } => reference.as_deref(),
            MarketplaceSource::Url { .. } | MarketplaceSource::Directory { .. } => None,
        }
    }

    pub fn display(&self) -> String {
        match self {
            MarketplaceSource::Github { repo, reference } => match reference {
                Some(r) => format!("{repo}#{r}"),
                None => repo.clone(),
            },
            MarketplaceSource::Git { url, .. } | MarketplaceSource::Url { url } => url.clone(),
            MarketplaceSource::Directory { path } => plain(path),
        }
    }

    pub(super) fn allows_file(&self) -> bool {
        match self {
            MarketplaceSource::Directory { .. } => true,
            MarketplaceSource::Git { url, .. } => {
                url.trim().to_ascii_lowercase().starts_with("file://")
            }
            MarketplaceSource::Github { .. } | MarketplaceSource::Url { .. } => false,
        }
    }
}

pub(crate) fn is_github_shorthand(raw: &str) -> bool {
    let mut parts = raw.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(owner), Some(repo), None) if is_namespace(owner) && is_namespace(repo)
    )
}

fn is_json_url(lower: &str) -> bool {
    let without_query = lower.split(['?', '#']).next().unwrap_or(lower);
    without_query.ends_with(".json")
}

/// Where a marketplace in the list came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum MarketplaceOrigin {
    Builtin,
    ClaudeCode,
    Project,
    Own,
}

#[derive(Debug, Clone)]
pub struct Known {
    pub name: String,
    pub source: MarketplaceSource,
    pub origin: MarketplaceOrigin,
}

impl Known {
    /// Whether this marketplace came from a local directory/file source and may
    /// reference local `file://` git entries.
    pub(super) fn allows_file(&self) -> bool {
        self.source.allows_file()
    }
    /// Where its `marketplace.json` is read from.
    pub fn dir(&self, config_dir: &Path) -> PathBuf {
        match &self.source {
            MarketplaceSource::Directory { path } => path.clone(),
            _ => {
                // Invariant: marketplace names are validated via `is_namespace` when loaded or added.
                assert!(
                    is_namespace(&self.name),
                    "invalid marketplace name «{}»",
                    self.name
                );
                config_dir.join(CLONES_DIR).join(&self.name)
            }
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ListFile {
    #[serde(default)]
    pub marketplaces: BTreeMap<String, Stored>,
    #[serde(default)]
    pub hidden: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Stored {
    pub source: MarketplaceSource,
}

impl ListFile {
    pub(super) fn load(config_dir: &Path) -> Self {
        std::fs::read_to_string(config_dir.join(LIST_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self, config_dir: &Path) -> Result<(), CoreError> {
        super::write_json(&config_dir.join(LIST_FILE), self)
    }
}

/// Every marketplace in the list, by name.
pub fn known(config_dir: &Path, claude_home: Option<&Path>) -> Vec<Known> {
    known_for_project(config_dir, claude_home, None)
}

/// Every marketplace in the list, including `extraKnownMarketplaces` declared
/// by `project` (in `.claude/settings.json` / `.yaca/settings.json`).
pub fn known_for_project(
    config_dir: &Path,
    claude_home: Option<&Path>,
    project: Option<&Path>,
) -> Vec<Known> {
    let list = ListFile::load(config_dir);
    let mut out: BTreeMap<String, Known> = BTreeMap::new();
    if let Some(home) = claude_home {
        for (name, source) in claude_known(home) {
            out.insert(
                name.clone(),
                Known {
                    name,
                    source,
                    origin: MarketplaceOrigin::ClaudeCode,
                },
            );
        }
    }
    if let Some(proj) = project {
        for (name, source) in project_known(proj) {
            out.entry(name.clone()).or_insert_with(|| Known {
                name,
                source,
                origin: MarketplaceOrigin::Project,
            });
        }
    }
    out.insert(
        OFFICIAL.into(),
        Known {
            name: OFFICIAL.into(),
            source: MarketplaceSource::Github {
                repo: OFFICIAL_REPO.into(),
                reference: None,
            },
            origin: MarketplaceOrigin::Builtin,
        },
    );
    for name in &list.hidden {
        out.remove(name);
    }
    for (name, stored) in list.marketplaces {
        if !is_namespace(&name) {
            continue;
        }
        out.insert(
            name.clone(),
            Known {
                name,
                source: stored.source,
                origin: MarketplaceOrigin::Own,
            },
        );
    }
    out.into_values().collect()
}

/// Claude Code's `known_marketplaces.json`, the sources Yaca can fetch.
fn claude_known(home: &Path) -> Vec<(String, MarketplaceSource)> {
    let file = home.join("plugins").join("known_marketplaces.json");
    let Some(Value::Object(doc)) = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
    else {
        return Vec::new();
    };
    parse_marketplace_map(&doc, None)
}

/// `extraKnownMarketplaces` declared by a project's `.claude/settings*.json`
/// or `.yaca/settings.json`.
fn project_known(project: &Path) -> Vec<(String, MarketplaceSource)> {
    let mut out = BTreeMap::new();
    for file in [
        project.join(".claude").join("settings.json"),
        project.join(".claude").join("settings.local.json"),
        crate::project::dir(project).join("settings.json"),
    ] {
        let Some(Value::Object(doc)) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        else {
            continue;
        };
        let Some(Value::Object(map)) = doc.get("extraKnownMarketplaces") else {
            continue;
        };
        for (name, source) in parse_marketplace_map(map, Some(project)) {
            out.insert(name, source);
        }
    }
    out.into_iter().collect()
}

fn parse_marketplace_map(
    doc: &Map<String, Value>,
    base_dir: Option<&Path>,
) -> Vec<(String, MarketplaceSource)> {
    doc.iter()
        .filter(|(name, _)| is_namespace(name))
        .filter_map(|(name, entry)| {
            let source = entry.get("source")?;
            let text = |key: &str| source.get(key).and_then(Value::as_str).map(str::to_string);
            let reference = text("ref");
            let parsed = match source.get("source").and_then(Value::as_str)? {
                "github" => {
                    let repo = text("repo")?;
                    if !is_github_shorthand(&repo)
                        || reference.as_deref().is_some_and(|r| r.starts_with('-'))
                    {
                        return None;
                    }
                    MarketplaceSource::Github { repo, reference }
                }
                "git" => {
                    let url = text("url")?;
                    if !is_safe_git_url(&url) {
                        return None;
                    }
                    MarketplaceSource::Git { url, reference }
                }
                "url" => {
                    let url = text("url")?;
                    super::http::check_http_url(&url).ok()?;
                    MarketplaceSource::Url { url }
                }
                "directory" => {
                    let raw = PathBuf::from(text("path")?);
                    let resolved = match base_dir {
                        Some(base) => {
                            let candidate = if raw.is_relative() {
                                base.join(&raw)
                            } else {
                                raw
                            };
                            let Ok(canon_base) = std::fs::canonicalize(base) else {
                                return None;
                            };
                            let Ok(canon_resolved) = std::fs::canonicalize(&candidate) else {
                                return None;
                            };
                            if !canon_resolved.starts_with(&canon_base) {
                                return None;
                            }
                            canon_resolved
                        }
                        None => raw,
                    };
                    MarketplaceSource::Directory { path: resolved }
                }
                _ => return None,
            };
            Some((name.clone(), parsed))
        })
        .collect()
}

fn is_safe_git_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.starts_with("\\\\")
        || trimmed.starts_with("//")
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("ssh://")
}

/// One plugin a marketplace offers.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub category: Option<String>,
    pub homepage: Option<String>,
    pub source: EntrySource,
    /// Claude Code's `strict`: `false` makes the entry the plugin's manifest.
    pub strict: bool,
    /// The entry as written, for a manifest made from it.
    pub fields: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntrySource {
    /// A directory inside the marketplace itself.
    Relative(String),
    /// A repository, at a branch or tag (`reference`) or exactly at `sha`, and
    /// a directory inside it (`path`).
    Git {
        url: String,
        reference: Option<String>,
        sha: Option<String>,
        path: Option<String>,
    },
    /// What Yaca cannot fetch (`npm`, `pip`, …), by its kind.
    Unsupported(String),
}

impl EntrySource {
    pub fn display(&self) -> String {
        match self {
            EntrySource::Relative(path) => path.clone(),
            EntrySource::Git { url, path, .. } => match path {
                Some(p) => format!("{url} → {p}"),
                None => url.clone(),
            },
            EntrySource::Unsupported(kind) => kind.clone(),
        }
    }
}

/// A marketplace's `marketplace.json`, read.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub name: String,
    /// `metadata.pluginRoot`: what relative sources are relative to.
    pub plugin_root: Option<String>,
    pub plugins: Vec<Entry>,
}

pub fn read(dir: &Path) -> Result<Manifest, String> {
    let file = manifest_path(dir)
        .ok_or_else(|| format!("{} is missing", plain(&dir.join(MANIFEST))))?;
    let text =
        std::fs::read_to_string(&file).map_err(|_| format!("{} is missing", plain(&file)))?;
    parse_manifest(&text)
}

pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let Value::Object(doc) = serde_json::from_str::<Value>(text)
        .map_err(|e| format!("marketplace.json is not JSON: {e}"))?
    else {
        return Err("marketplace.json is not an object".into());
    };
    let name = match doc.get("name").and_then(Value::as_str) {
        Some(n) if is_namespace(n) => n.to_string(),
        Some(n) => return Err(format!("the marketplace name «{n}» cannot be used")),
        None => return Err("marketplace.json has no name".into()),
    };
    let plugin_root = doc
        .get("metadata")
        .and_then(|m| m.get("pluginRoot"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let plugins = doc
        .get("plugins")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(entry).collect())
        .unwrap_or_default();
    Ok(Manifest {
        name,
        plugin_root,
        plugins,
    })
}

fn entry(value: &Value) -> Option<Entry> {
    let fields = value.as_object()?.clone();
    let name = fields
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| is_namespace(n))?
        .to_string();
    let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_string);
    let source = match fields.get("source") {
        Some(Value::String(path)) => EntrySource::Relative(path.clone()),
        Some(Value::Object(s)) => source(s),
        _ => EntrySource::Unsupported("—".into()),
    };
    Some(Entry {
        description: text("description"),
        version: text("version"),
        category: text("category"),
        homepage: text("homepage"),
        strict: fields
            .get("strict")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        name,
        source,
        fields,
    })
}

fn source(s: &Map<String, Value>) -> EntrySource {
    let text = |key: &str| s.get(key).and_then(Value::as_str).map(str::to_string);
    let kind = text("source").unwrap_or_default();
    if matches!(kind.as_str(), "local" | "directory") {
        if let Some(path) = text("path") {
            return EntrySource::Relative(path);
        }
    }
    let url = match kind.as_str() {
        "github" => text("repo")
            .filter(|r| is_github_shorthand(r.trim()))
            .map(|r| format!("https://github.com/{}.git", r.trim())),
        "url" | "git" | "git-subdir" => text("url").and_then(|raw| {
            let trimmed = raw.trim();
            if is_github_shorthand(trimmed) {
                Some(format!("https://github.com/{trimmed}.git"))
            } else if is_safe_entry_git_url(trimmed) {
                Some(trimmed.to_string())
            } else {
                None
            }
        }),
        _ => None,
    };
    let reference = text("ref").filter(|r| !r.trim().starts_with('-'));
    let sha = text("sha").filter(|r| !r.trim().starts_with('-'));
    match url {
        Some(url) => EntrySource::Git {
            url,
            reference,
            sha,
            path: text("path"),
        },
        None => EntrySource::Unsupported(if kind.is_empty() { "—".into() } else { kind }),
    }
}

fn is_safe_entry_git_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.starts_with("\\\\")
        || trimmed.starts_with("//")
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("ext::") || lower.starts_with("fd::") {
        return false;
    }
    if let Some(after_file) = lower.strip_prefix("file://") {
        if !after_file.starts_with('/') {
            let auth = after_file.split('/').next().unwrap_or_default();
            return auth.eq_ignore_ascii_case("localhost");
        }
        return true;
    }
    is_safe_git_url(trimmed) || lower.starts_with("git://")
}
