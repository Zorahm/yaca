//! What decides which plugins exist and which are on.
//!
//! Yaca's switches are its own file, `<config dir>/plugins.json`. A plugin it
//! has no switch for takes its default from where it came from: what Claude
//! Code says for a plugin Claude Code installed, on for one put in Yaca's own
//! directory. Claude Code's files are read and never written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::PluginDiagnostic;
use crate::error::CoreError;
use crate::workspace::roots::plain;

const SWITCHES: &str = "plugins.json";

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Switches {
    #[serde(default)]
    enabled: BTreeMap<String, bool>,
    #[serde(default)]
    project_enabled: BTreeMap<String, bool>,
    #[serde(default)]
    preferred: BTreeMap<String, String>,
    #[serde(default)]
    ignored_duplicates: BTreeMap<String, bool>,
}

impl Switches {
    pub(super) fn preferred(&self, name: &str) -> Option<&str> {
        self.preferred.get(name).map(String::as_str)
    }
    pub(super) fn prefer(&mut self, name: &str, path: &str) {
        self.preferred.insert(name.into(), path.into());
        self.ignored_duplicates.remove(name);
    }
    pub(super) fn ignored(&self, name: &str) -> bool {
        self.ignored_duplicates.get(name).copied().unwrap_or(false)
    }
    pub(super) fn ignore(&mut self, name: &str, ignored: bool) {
        self.ignored_duplicates.insert(name.into(), ignored);
    }
    /// A file that is missing or broken reads as no switches: every plugin
    /// then takes its default, which is the state before anything was set.
    pub(super) fn load(config_dir: &Path) -> Self {
        std::fs::read_to_string(config_dir.join(SWITCHES))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub(super) fn get(&self, id: &str) -> Option<bool> {
        self.enabled.get(id).copied()
    }

    pub(super) fn set(&mut self, id: &str, on: bool) {
        self.enabled.insert(id.to_string(), on);
    }

    pub(super) fn get_project(&self, project: &Path, id: &str) -> Option<bool> {
        self.project_enabled
            .get(&project_switch_key(project, id))
            .copied()
    }

    pub(super) fn set_project(&mut self, project: &Path, id: &str, on: bool) {
        self.project_enabled
            .insert(project_switch_key(project, id), on);
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.enabled.remove(id);
    }

    pub(super) fn save(&self, config_dir: &Path) -> Result<(), CoreError> {
        std::fs::create_dir_all(config_dir).map_err(|e| {
            CoreError::Config(format!("cannot create {}: {e}", config_dir.display()))
        })?;
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| CoreError::Config(format!("cannot assemble the plugin list: {e}")))?;
        std::fs::write(config_dir.join(SWITCHES), text)
            .map_err(|e| CoreError::Config(format!("cannot write the plugin list: {e}")))
    }
}

/// The directories under Yaca's own plugin directory, in name order.
pub(super) fn own_plugins(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// One plugin Claude Code installed for the human.
pub(super) struct Install {
    pub id: String,
    pub path: PathBuf,
    pub scope: super::PluginScope,
}

/// `plugins/installed_plugins.json`, both `scope: user` and (when `project` is
/// given) `scope: project` / `local` matching that project path. In id order.
pub(super) fn claude_installs(
    home: &Path,
    project: Option<&Path>,
    diagnostics: &mut Vec<PluginDiagnostic>,
) -> Vec<Install> {
    let file = home.join("plugins").join("installed_plugins.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Vec::new();
    };
    let Ok(Value::Object(doc)) = serde_json::from_str::<Value>(&text) else {
        diagnostics.push(PluginDiagnostic {
            path: plain(&file),
            message: "cannot be parsed, Claude Code plugins are not loaded".into(),
        });
        return Vec::new();
    };
    let Some(Value::Object(plugins)) = doc.get("plugins") else {
        return Vec::new();
    };
    let canon_project = project.and_then(|p| std::fs::canonicalize(p).ok());
    let mut out = Vec::new();
    for (id, entry) in plugins {
        // Version 2 keeps a list of installs per plugin; version 1 kept one.
        let installs: Vec<&Value> = match entry {
            Value::Array(list) => list.iter().collect(),
            single @ Value::Object(_) => vec![single],
            _ => continue,
        };
        let project_match = canon_project.as_ref().and_then(|proj| {
            installs.iter().copied().find(|i| {
                let scope = i.get("scope").and_then(Value::as_str);
                if !matches!(scope, Some("project" | "local")) {
                    return false;
                }
                i.get("projectPath")
                    .and_then(Value::as_str)
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    .is_some_and(|p| p == *proj)
            })
        });
        let (chosen, scope) = if let Some(entry) = project_match {
            (Some(entry), super::PluginScope::Project)
        } else {
            (
                installs.into_iter().find(|i| {
                    i.get("scope")
                        .and_then(Value::as_str)
                        .is_none_or(|s| s == "user")
                }),
                super::PluginScope::User,
            )
        };
        let Some(path) = chosen
            .and_then(|i| i.get("installPath"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        out.push(Install {
            id: id.clone(),
            path: PathBuf::from(path),
            scope,
        });
    }
    out
}

fn project_switch_key(project: &Path, id: &str) -> String {
    let canonical = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    format!("{}::{id}", plain(&canonical))
}

/// `enabledPlugins` of Claude Code's own user settings. Project-level
/// `.claude/settings*.json` files are intentionally ignored so an untrusted
/// repository cannot turn plugins on without user consent.
pub(super) fn claude_enabled(home: &Path, _project: Option<&Path>) -> BTreeMap<String, bool> {
    read_enabled_map(&home.join("settings.json"))
}

fn read_enabled_map(file: &Path) -> BTreeMap<String, bool> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|doc| doc.get("enabledPlugins").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}
