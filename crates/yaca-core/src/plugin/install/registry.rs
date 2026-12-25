//! `<config dir>/installed_plugins.json`: what Yaca installed, and from where.
//!
//! Enough to load each plugin (`path`) and to update it (`from`). `content` is
//! a hash of the installed files, which is how an update tells a new version
//! from the same one fetched again: a marketplace's commit moves for every
//! plugin in it, a plugin's own files only when the plugin changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::plugin::PluginScope;

pub const FILE: &str = "installed_plugins.json";

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Registry {
    #[serde(default)]
    pub plugins: BTreeMap<String, Install>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Install {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub path: PathBuf,
    pub version: String,
    pub from: From,
    #[serde(default)]
    pub scope: PluginScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The commit the files came from, when they came from git.
    #[serde(default)]
    pub revision: Option<String>,
    pub content: String,
    /// Seconds since the Unix epoch.
    pub installed_at: u64,
}

impl Install {
    pub(super) fn plugin_id<'a>(&'a self, registry_key: &'a str) -> &'a str {
        self.id.as_deref().unwrap_or(registry_key)
    }

    pub(super) fn source_display(&self) -> String {
        match &self.from {
            From::Marketplace { marketplace, .. } => marketplace.clone(),
            From::Address { address } => address.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(super) enum From {
    Marketplace {
        marketplace: String,
        entry: String,
    },
    /// `yaca plugins install <address>`: what was typed, to fetch again.
    Address {
        address: String,
    },
}

/// One record from `installed_plugins.json` for the plugin loader.
pub struct InstalledRecord {
    pub id: String,
    pub path: PathBuf,
    pub scope: PluginScope,
    pub source: String,
}

impl Registry {
    pub(super) fn load(config_dir: &Path) -> Self {
        std::fs::read_to_string(config_dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Reads `installed_plugins.json` strictly so corrupt or unreadable files
    /// fail loudly instead of being overwritten with an empty registry.
    pub(super) fn load_strict(config_dir: &Path) -> Result<Self, CoreError> {
        let path = config_dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| CoreError::Config(format!("{} could not be parsed: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    pub(super) fn entry_key(
        id: &str,
        scope: PluginScope,
        canonical_project: Option<&Path>,
    ) -> String {
        match scope {
            PluginScope::User => id.to_string(),
            PluginScope::Project => match canonical_project {
                Some(proj) => format!("{id}#project:{}", proj.display()),
                None => id.to_string(),
            },
        }
    }

    pub(super) fn find_key(&self, id_or_key: &str) -> Option<String> {
        if self.plugins.contains_key(id_or_key) {
            return Some(id_or_key.to_string());
        }
        self.plugins
            .iter()
            .find(|(k, v)| v.plugin_id(k) == id_or_key)
            .map(|(k, _)| k.clone())
    }

    pub(super) fn save(&self, config_dir: &Path) -> Result<(), CoreError> {
        super::write_json(&config_dir.join(FILE), self)
    }
}

/// Every user-scoped plugin Yaca installed, by id, for the loader.
pub fn installed(config_dir: &Path) -> Vec<(String, PathBuf)> {
    installed_records(config_dir, None)
        .into_iter()
        .map(|r| (r.id, r.path))
        .collect()
}

/// Plugins installed by Yaca that apply to `project` (all user-scoped plugins,
/// plus project-scoped plugins matching `project`). Project installs come first
/// so they can override a user install of the same name.
pub fn installed_records(config_dir: &Path, project: Option<&Path>) -> Vec<InstalledRecord> {
    let canon_project = project.and_then(|p| std::fs::canonicalize(p).ok());
    let mut project_scoped = Vec::new();
    let mut user_scoped = Vec::new();
    for (key, install) in Registry::load(config_dir).plugins {
        let id = install.plugin_id(&key).to_string();
        let source = install.source_display();
        match install.scope {
            PluginScope::Project => {
                let matches = canon_project.as_ref().is_some_and(|proj| {
                    install
                        .project
                        .as_deref()
                        .and_then(|p| std::fs::canonicalize(p).ok())
                        .is_some_and(|p| p == *proj)
                });
                if matches {
                    project_scoped.push(InstalledRecord {
                        id,
                        path: install.path,
                        scope: PluginScope::Project,
                        source,
                    });
                }
            }
            PluginScope::User => {
                user_scoped.push(InstalledRecord {
                    id,
                    path: install.path,
                    scope: PluginScope::User,
                    source,
                });
            }
        }
    }
    project_scoped.extend(user_scoped);
    project_scoped
}

/// A hash over every file under `dir`, by relative path and bytes, in a fixed
/// order.
pub(crate) fn content_hash(dir: &Path) -> String {
    let mut files = Vec::new();
    collect(dir, dir, &mut files);
    files.sort();
    let mut hasher = blake3::Hasher::new();
    for (rel, path) in files {
        hasher.update(rel.as_bytes());
        hasher.update(&[0]);
        if let Ok(bytes) = std::fs::read(&path) {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
    }
    hasher.finalize().to_hex()[..16].to_string()
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(base, &path, out);
        } else if kind.is_file() {
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
}
