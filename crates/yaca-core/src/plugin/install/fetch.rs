//! Getting a plugin's files into a staging directory, from wherever its
//! source says they are.
//!
//! Nothing that arrives is run: no `npm install`, no build step, no script the
//! package ships. A plugin is files, and what the files declare runs only once
//! the plugin is loaded into a session — through the same hooks and MCP rules
//! as a plugin put in place by hand.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::git;
use super::marketplace::{Entry, EntrySource, Manifest};
use crate::plugin::{agent, claude, contained};

/// A package in the staging directory.
pub(super) struct Fetched {
    pub package: PathBuf,
    /// The commit the files came from, when they came from git.
    pub revision: Option<String>,
}

/// The entry's files, under `staging/package`.
pub(super) fn from_entry(
    market_dir: &Path,
    manifest: &Manifest,
    entry: &Entry,
    staging: &Path,
    allow_file: bool,
) -> Result<Fetched, String> {
    let package = staging.join("package");
    let revision = match &entry.source {
        EntrySource::Relative(rel) => {
            let market = std::fs::canonicalize(market_dir)
                .map_err(|e| format!("the marketplace cannot be opened: {e}"))?;
            let from = resolve_relative(&market, manifest.plugin_root.as_deref(), rel)
                .ok_or_else(|| {
                    format!("plugin path «{rel}» was not found inside the marketplace")
                })?;
            git::copy_tree(&from, &package)?;
            git::head(&market)
        }
        EntrySource::Git {
            url,
            reference,
            sha,
            path,
        } => {
            let download = staging.join("download");
            let revision = sha.as_deref().or(reference.as_deref());
            let commit = git::fetch_with_opts(url, revision, &download, allow_file)?;
            let root = std::fs::canonicalize(&download).map_err(|e| e.to_string())?;
            let from = match path {
                Some(p) => contained(&root, &root.join(trim(p)))
                    .ok_or_else(|| format!("the repository has no directory «{p}»"))?,
                None => root,
            };
            git::copy_tree(&from, &package)?;
            Some(commit)
        }
        EntrySource::Unsupported(kind) => {
            return Err(format!("source «{kind}» is not supported in Yaca"))
        }
    };
    apply_entry(&package, entry)?;
    Ok(Fetched { package, revision })
}

/// A package from an address a human typed: a folder, `owner/repo`, or a git
/// address.
pub(super) fn from_address(raw: &str, staging: &Path) -> Result<Fetched, String> {
    let package = staging.join("package");
    let raw = raw.trim();
    if Path::new(raw).is_dir() {
        git::copy_tree(Path::new(raw), &package)?;
        return Ok(Fetched {
            package,
            revision: git::head(Path::new(raw)),
        });
    }
    let (url, reference) = match super::marketplace::MarketplaceSource::parse(raw)? {
        super::marketplace::MarketplaceSource::Github { repo, reference } => {
            (format!("https://github.com/{repo}.git"), reference)
        }
        super::marketplace::MarketplaceSource::Git { url, reference } => (url, reference),
        super::marketplace::MarketplaceSource::Url { .. } => {
            return Err("a JSON marketplace URL cannot be installed directly as a single plugin".into())
        }
        super::marketplace::MarketplaceSource::Directory { path } => {
            git::copy_tree(&path, &package)?;
            return Ok(Fetched {
                package,
                revision: git::head(&path),
            });
        }
    };
    let download = staging.join("download");
    let commit = git::fetch(&url, reference.as_deref(), &download)?;
    git::copy_tree(&download, &package)?;
    Ok(Fetched {
        package,
        revision: Some(commit),
    })
}

/// Fetches a git repository at `url` (optional `reference` and optional
/// `subpath`) into `staging/package`.
pub(super) fn from_git(
    url: &str,
    reference: Option<&str>,
    subpath: Option<&str>,
    staging: &Path,
) -> Result<Fetched, String> {
    let package = staging.join("package");
    let download = staging.join("download");
    let commit = git::fetch(url, reference, &download)?;
    let root = std::fs::canonicalize(&download).map_err(|e| e.to_string())?;
    let from = match subpath {
        Some(p) if !trim(p).is_empty() => contained(&root, &root.join(trim(p)))
            .ok_or_else(|| format!("the repository has no directory «{p}»"))?,
        _ => root,
    };
    git::copy_tree(&from, &package)?;
    Ok(Fetched {
        package,
        revision: Some(commit),
    })
}

/// Maximum size of a remote `marketplace.json` fetched directly over HTTP.
const MAX_MARKETPLACE_JSON_BYTES: usize = 2 * 1024 * 1024;

/// Downloads a remote `marketplace.json` URL and writes it into `target` as
/// `.claude-plugin/marketplace.json`, returning the parsed manifest.
pub(super) fn fetch_marketplace_url(
    url: &str,
    target: &Path,
) -> Result<Manifest, String> {
    let text = super::http::get_text(url, MAX_MARKETPLACE_JSON_BYTES)?;
    let manifest = super::marketplace::parse_manifest(&text)?;
    let dest = target.join(super::marketplace::MANIFEST);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&dest, text).map_err(|e| format!("cannot write marketplace.json: {e}"))?;
    Ok(manifest)
}

/// Resolves a relative entry path inside `market`.
///
/// `metadata.pluginRoot` is intended as a base directory for bare relative
/// entries (`"my-plugin"`). When an entry explicitly begins with `./` or `/`
/// and already resolves from the marketplace root (e.g. `pluginRoot: "./plugins"`
/// alongside `source: "./plugins/foo"` or `source: "./"`), the root-relative
/// path wins instead of doubling `plugins/plugins/foo`.
fn resolve_relative(market: &Path, plugin_root: Option<&str>, rel: &str) -> Option<PathBuf> {
    let clean = trim(rel);
    if let Some(root) = plugin_root {
        let prefixed = market.join(trim(root)).join(clean);
        if rel.starts_with("./") || rel.starts_with('/') {
            if let Some(direct) = contained(market, &market.join(clean)) {
                return Some(direct);
            }
            return contained(market, &prefixed);
        }
        return contained(market, &prefixed).or_else(|| contained(market, &market.join(clean)));
    }
    contained(market, &market.join(clean))
}

fn trim(path: &str) -> &str {
    path.trim_start_matches("./").trim_start_matches('/')
}

/// What the marketplace entry says about the plugin, made its manifest where
/// Claude Code would read it so: with `strict: false`, or when the package has
/// no manifest of its own. A package in the Agent Plugins format keeps its own
/// manifest, since a Claude one beside it would change how it is read.
pub(super) fn apply_entry(package: &Path, entry: &Entry) -> Result<(), String> {
    let manifest_path = package.join(claude::MANIFEST_DIR).join(claude::MANIFEST);
    let has_claude = manifest_path.is_file();
    let has_agent = package.join(agent::MANIFEST).is_file();
    if has_agent {
        // Never write a Claude manifest alongside an Agent Plugins manifest;
        // Claude's loader takes precedence and would hijack the package.
        return Ok(());
    }
    if entry.strict && has_claude {
        // Fill missing display metadata from the marketplace entry without
        // overwriting anything the plugin's own manifest defines.
        let text = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("cannot read manifest: {e}"))?;
        let mut manifest: Map<String, Value> = serde_json::from_str(&text)
            .map_err(|e| format!("corrupt plugin manifest {}: {e}", manifest_path.display()))?;
        let mut changed = false;
        for key in ["description", "version", "homepage"] {
            if !manifest.contains_key(key) {
                if let Some(val) = entry.fields.get(key) {
                    manifest.insert(key.to_string(), val.clone());
                    changed = true;
                }
            }
        }
        if changed {
            let text = serde_json::to_string_pretty(&Value::Object(manifest))
                .map_err(|e| e.to_string())?;
            std::fs::write(&manifest_path, text)
                .map_err(|e| format!("cannot write the manifest: {e}"))?;
        }
        return Ok(());
    }
    let mut manifest: Map<String, Value> = if has_claude {
        let text = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("cannot read manifest: {e}"))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("corrupt plugin manifest {}: {e}", manifest_path.display()))?
    } else {
        Map::new()
    };
    for (key, value) in &entry.fields {
        if !["source", "strict", "category", "tags"].contains(&key.as_str()) {
            manifest.insert(key.clone(), value.clone());
        }
    }
    if !entry.strict {
        manifest.insert("strict".into(), Value::Bool(false));
    }
    std::fs::create_dir_all(package.join(claude::MANIFEST_DIR)).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&Value::Object(manifest)).map_err(|e| e.to_string())?;
    std::fs::write(&manifest_path, text).map_err(|e| format!("cannot write the manifest: {e}"))
}
