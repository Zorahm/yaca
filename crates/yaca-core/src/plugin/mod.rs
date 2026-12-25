//! Plugins: packages of skills, commands, MCP servers and hooks, in either of
//! two formats.
//!
//! * Claude Code's (`.claude-plugin/plugin.json`), read leniently ([`claude`]).
//! * Agent Plugins 1.0 (agent-plugins.org, root `plugin.json`), read as
//!   strictly as its specification asks ([`agent`]).
//!
//! A package that carries both is read as Claude Code's: it has more
//! components, and joining the two would load each MCP server twice.
//!
//! Where plugins come from ([`PluginSources`]), in this order:
//!
//! 1. `<config dir>/plugins/<dir>/` — Yaca's own, put there by hand.
//! 2. What Yaca installed from a marketplace or an address ([`install`]).
//! 3. What Claude Code installed for the human (`scope: user` in
//!    `~/.claude/plugins/installed_plugins.json`). Read, never written: Yaca
//!    keeps its own switches and its own data directories.
//!
//! Every component carries the plugin's name as a prefix — `superpowers:tdd`,
//! `/tools:review`, the MCP server `plugin:tools:files` — so two plugins never
//! fight over a name, and the first of two plugins with one name wins.
//!
//! Application-level, like the human's `mcp.json`: the applications load the
//! plugins and hand the enabled ones to the core through
//! [`SessionConfig::plugins`](crate::SessionConfig). A test session has none,
//! so what it does never depends on the machine it runs on.

pub mod agent;
pub mod claude;
pub mod hooks;
pub mod install;
mod presentation;
mod specs;
mod state;
pub use presentation::{
    PluginAgent, PluginCommand, PluginContents, PluginDuplicate, PluginHookSummary, PluginServer,
};
pub use specs::{commands, lsp_specs, mcp_specs};

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::CoreError;
use crate::lsp::LspServerSettings;
use crate::mcp::McpServerSettings;
use crate::slash::SlashCommand;
use crate::workspace::roots::plain;
use hooks::PluginHook;

/// Yaca's own plugins, under the configuration directory.
pub const DIR: &str = "plugins";
/// Where each plugin's `PLUGIN_DATA` lives, under the configuration directory.
pub const DATA_DIR: &str = "plugin-data";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum PluginFormat {
    Claude,
    AgentPlugins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum PluginOrigin {
    /// `<config dir>/plugins/` or `<project>/.yaca/plugins/`.
    Yaca,
    /// Installed by Claude Code.
    ClaudeCode,
    /// Installed by Yaca, from a marketplace or an address (`install`).
    Marketplace,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum PluginScope {
    #[default]
    User,
    Project,
}

/// A plugin, loaded.
#[derive(Debug, Clone)]
pub struct Plugin {
    /// What the switches are keyed by: the manifest name for Yaca's own,
    /// `name@marketplace` for installed plugins.
    pub id: String,
    /// The prefix of its components.
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    /// Canonical.
    pub root: PathBuf,
    /// `PLUGIN_DATA`: Yaca's, never Claude Code's.
    pub data: PathBuf,
    pub format: PluginFormat,
    pub origin: PluginOrigin,
    pub scope: PluginScope,
    /// Human-readable origin label (marketplace name, repo URL, etc.).
    pub source: Option<String>,
    pub enabled: bool,
    pub skill_dirs: Vec<PathBuf>,
    /// Directories or `.md` files of named subagents (`agents/`), Claude Code's format.
    pub agent_dirs: Vec<PathBuf>,
    /// Named `<plugin>:<command>`, the plugin's root put in their bodies.
    pub commands: Vec<SlashCommand>,
    /// By the plugin's own names; [`mcp_specs`] prefixes them.
    pub mcp_servers: BTreeMap<String, McpServerSettings>,
    /// By the plugin's own names; [`lsp_specs`] prefixes them.
    pub lsp_servers: BTreeMap<String, LspServerSettings>,
    pub hooks: Vec<PluginHook>,
    /// What did not load and why, in words for the human.
    pub notes: Vec<String>,
}

/// What a format's reader makes of a package, before Yaca decides who it is.
#[derive(Debug, Default)]
pub struct Contents {
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub skill_dirs: Vec<PathBuf>,
    pub agent_dirs: Vec<PathBuf>,
    pub commands: Vec<SlashCommand>,
    pub mcp_servers: BTreeMap<String, McpServerSettings>,
    pub lsp_servers: BTreeMap<String, LspServerSettings>,
    pub hooks: Vec<PluginHook>,
    pub notes: Vec<String>,
}

impl Contents {
    pub(crate) fn named(
        name: String,
        version: Option<String>,
        description: Option<String>,
    ) -> Self {
        Contents {
            name,
            version,
            description,
            ..Default::default()
        }
    }
}

/// `path` resolved, if it stays inside `root` (canonical) once links are
/// followed. `None` for a path that leaves it, and for one that does not exist.
pub(crate) fn contained(root: &Path, path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    real.starts_with(root).then_some(real)
}

/// Something about a plugin that kept it from loading at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PluginDiagnostic {
    pub path: String,
    pub message: String,
}

/// A plugin as the settings window and the CLI show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub origin: PluginOrigin,
    pub scope: PluginScope,
    pub source: Option<String>,
    pub format: PluginFormat,
    pub enabled: bool,
    pub path: String,
    pub skills: u32,
    pub agents: u32,
    pub commands: u32,
    pub mcp_servers: u32,
    pub lsp_servers: u32,
    pub hooks: u32,
    pub notes: Vec<String>,
    pub contents: PluginContents,
    pub duplicates: Vec<PluginDuplicate>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PluginReport {
    pub plugins: Vec<PluginSummary>,
    pub diagnostics: Vec<PluginDiagnostic>,
}

/// Where plugins are looked for.
#[derive(Debug, Clone)]
pub struct PluginSources {
    config_dir: PathBuf,
    /// Claude Code's directory, `~/.claude`. `None` reads only Yaca's own.
    claude_home: Option<PathBuf>,
    /// Active project root, for project-scoped plugins (`.yaca/plugins/` and
    /// project installs in `installed_plugins.json` / Claude Code).
    project: Option<PathBuf>,
}

impl PluginSources {
    pub fn new(config_dir: impl Into<PathBuf>, claude_home: Option<PathBuf>) -> Self {
        PluginSources {
            config_dir: config_dir.into(),
            claude_home,
            project: None,
        }
    }

    /// Yaca's own and Claude Code's, where this machine keeps them.
    pub fn standard(config_dir: &Path) -> Self {
        PluginSources::new(config_dir, claude_home())
    }

    /// Includes project-scoped plugins for `project` ahead of user-scoped ones.
    pub fn with_project(mut self, project: Option<PathBuf>) -> Self {
        self.project = project;
        self
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Every plugin found, enabled or not, and the reasons for those that
    /// would not load. User-scoped sources load before project-scoped ones so
    /// a cloned repository cannot shadow the user's own plugins.
    pub fn load(&self) -> PluginCatalog {
        let switches = state::Switches::load(&self.config_dir);
        let mut catalog = PluginCatalog::default();
        let data_root = self.config_dir.join(DATA_DIR);
        let proj = self.project.as_deref();

        for dir in state::own_plugins(&self.config_dir.join(DIR)) {
            catalog.add(
                &dir,
                None,
                PluginOrigin::Yaca,
                PluginScope::User,
                None,
                &data_root,
                &switches,
                proj,
            );
        }
        let installed = install::installed_records(&self.config_dir, proj);
        // Ahead of Claude Code's: the same plugin installed in both is Yaca's
        // copy, which Yaca updates.
        for rec in installed.iter().filter(|r| r.scope == PluginScope::User) {
            catalog.add(
                &rec.path,
                Some((rec.id.clone(), None)),
                PluginOrigin::Marketplace,
                rec.scope,
                Some(rec.source.clone()),
                &data_root,
                &switches,
                proj,
            );
        }
        let (claude_user, claude_project): (Vec<_>, Vec<_>) = match &self.claude_home {
            Some(home) => {
                let enabled_in_claude = state::claude_enabled(home, proj);
                state::claude_installs(home, proj, &mut catalog.diagnostics)
                    .into_iter()
                    .map(|install| {
                        let fallback = enabled_in_claude.get(&install.id).copied();
                        (install, fallback)
                    })
                    .partition(|(install, _)| install.scope == PluginScope::User)
            }
            None => (Vec::new(), Vec::new()),
        };
        for (install, fallback) in claude_user {
            let source = install
                .id
                .split_once('@')
                .map(|(_, market)| market.to_string());
            catalog.add(
                &install.path,
                Some((install.id, fallback)),
                PluginOrigin::ClaudeCode,
                install.scope,
                source,
                &data_root,
                &switches,
                proj,
            );
        }

        if let Some(proj) = proj {
            for dir in state::own_plugins(&crate::project::dir(proj).join(DIR)) {
                catalog.add(
                    &dir,
                    None,
                    PluginOrigin::Yaca,
                    PluginScope::Project,
                    None,
                    &data_root,
                    &switches,
                    Some(proj),
                );
            }
        }
        for rec in installed.into_iter().filter(|r| r.scope == PluginScope::Project) {
            catalog.add(
                &rec.path,
                Some((rec.id, None)),
                PluginOrigin::Marketplace,
                rec.scope,
                Some(rec.source),
                &data_root,
                &switches,
                proj,
            );
        }
        for (install, fallback) in claude_project {
            let source = install
                .id
                .split_once('@')
                .map(|(_, market)| market.to_string());
            catalog.add(
                &install.path,
                Some((install.id, fallback)),
                PluginOrigin::ClaudeCode,
                install.scope,
                source,
                &data_root,
                &switches,
                proj,
            );
        }
        catalog
    }
}

/// `~/.claude`, or where `CLAUDE_CONFIG_DIR` says Claude Code keeps it.
pub fn claude_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".claude"))
}

/// The plugins found under a [`PluginSources`].
#[derive(Debug, Clone, Default)]
pub struct PluginCatalog {
    plugins: Vec<Plugin>,
    diagnostics: Vec<PluginDiagnostic>,
    duplicates: BTreeMap<String, Vec<PluginDuplicate>>,
}

impl PluginCatalog {
    pub fn plugins(&self) -> &[Plugin] {
        &self.plugins
    }

    pub fn diagnostics(&self) -> &[PluginDiagnostic] {
        &self.diagnostics
    }

    /// The ones a session gets.
    pub fn enabled(&self) -> Vec<Plugin> {
        self.plugins.iter().filter(|p| p.enabled).cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|p| p.id == id)
    }

    /// `installed` is the id the plugin was installed under and the switch its
    /// installer keeps for it (Claude Code's `enabledPlugins`); `None` for a
    /// plugin put in Yaca's folder by hand.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        dir: &Path,
        installed: Option<(String, Option<bool>)>,
        origin: PluginOrigin,
        scope: PluginScope,
        source: Option<String>,
        data_root: &Path,
        switches: &state::Switches,
        project: Option<&Path>,
    ) {
        let shown = plain(dir);
        let Ok(root) = std::fs::canonicalize(dir) else {
            return self.reject(&shown, "the plugin directory cannot be opened".into());
        };
        let installed_as = installed
            .as_ref()
            .map(|(id, _)| id.split('@').next().unwrap_or(id).to_string());
        let (format, contents) = match read_package(&root, installed_as.as_deref()) {
            Ok(read) => read,
            Err(why) => return self.reject(&shown, why),
        };
        if let Some(at) = self.plugins.iter().position(|p| p.name == contents.name) {
            let first = &self.plugins[at];
            let why = format!(
                "plugin «{}» is already loaded from {}",
                contents.name,
                plain(&first.root)
            );
            let prefer_incoming = switches.preferred(&contents.name) == Some(plain(&root).as_str());
            let duplicate = PluginDuplicate {
                path: if prefer_incoming {
                    plain(&first.root)
                } else {
                    plain(&root)
                },
                origin: if prefer_incoming {
                    first.origin
                } else {
                    origin
                },
                id: if prefer_incoming {
                    first.id.clone()
                } else {
                    installed
                        .as_ref()
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| contents.name.clone())
                },
                message: why,
                ignored: switches.ignored(&contents.name),
            };
            self.duplicates
                .entry(contents.name.clone())
                .or_default()
                .push(duplicate);
            if prefer_incoming {
                self.plugins.remove(at);
            } else {
                return;
            }
        }

        let (id, fallback) = match installed {
            Some((id, in_claude)) => (
                id,
                if scope == PluginScope::Project {
                    in_claude.unwrap_or(false)
                } else {
                    in_claude.unwrap_or(true)
                },
            ),
            None => (contents.name.clone(), scope != PluginScope::Project),
        };
        let enabled = if scope == PluginScope::Project {
            project
                .and_then(|proj| switches.get_project(proj, &id))
                .unwrap_or(fallback)
        } else {
            switches.get(&id).unwrap_or(fallback)
        };
        let data = data_root.join(data_name(&id));
        self.plugins.push(Plugin {
            enabled,
            id,
            name: contents.name,
            version: contents.version,
            description: contents.description,
            root,
            data,
            format,
            origin,
            scope,
            source,
            skill_dirs: contents.skill_dirs,
            agent_dirs: contents.agent_dirs,
            commands: contents.commands,
            mcp_servers: contents.mcp_servers,
            lsp_servers: contents.lsp_servers,
            hooks: contents.hooks,
            notes: contents.notes,
        });
    }

    fn reject(&mut self, path: &str, message: String) {
        self.diagnostics.push(PluginDiagnostic {
            path: path.to_string(),
            message,
        });
    }

    pub fn report(&self) -> PluginReport {
        PluginReport {
            plugins: self
                .plugins
                .iter()
                .map(|p| {
                    let mut s = presentation::summary(p);
                    s.duplicates = self.duplicates.get(&p.name).cloned().unwrap_or_default();
                    s
                })
                .collect(),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

/// Reads a package in whichever format it is in. `installed_as` is the name an
/// installer gave it: what was installed is a Claude Code plugin with or
/// without a manifest, and without one it takes that name.
pub(crate) fn read_package(
    root: &Path,
    installed_as: Option<&str>,
) -> Result<(PluginFormat, Contents), String> {
    if root
        .join(claude::MANIFEST_DIR)
        .join(claude::MANIFEST)
        .is_file()
    {
        Ok((PluginFormat::Claude, claude::load(root, installed_as)?))
    } else if root.join(agent::MANIFEST).is_file() {
        Ok((PluginFormat::AgentPlugins, agent::load(root)?))
    } else if installed_as.is_some() {
        Ok((PluginFormat::Claude, claude::load(root, installed_as)?))
    } else {
        Err("no manifest: neither .claude-plugin/plugin.json nor plugin.json".into())
    }
}

/// A directory name for an id: `name@marketplace` keeps its `@`, anything a
/// filesystem might refuse becomes `_`.
fn data_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Turns a plugin on or off for the sessions opened after this.
pub fn set_enabled(config_dir: &Path, id: &str, enabled: bool) -> Result<(), CoreError> {
    set_enabled_in(config_dir, None, id, enabled)
}

/// Turns a plugin on or off, scoping the switch to `project` when the
/// matching plugin is project-scoped so enabling a plugin in one repository
/// never enables an identically named plugin in another.
pub fn set_enabled_in(
    config_dir: &Path,
    project: Option<&Path>,
    id: &str,
    enabled: bool,
) -> Result<(), CoreError> {
    let mut switches = state::Switches::load(config_dir);
    let is_project_plugin = project.is_some_and(|proj| {
        PluginSources::standard(config_dir)
            .with_project(Some(proj.to_path_buf()))
            .load()
            .get(id)
            .is_some_and(|p| p.scope == PluginScope::Project)
    });
    if let (true, Some(proj)) = (is_project_plugin, project) {
        switches.set_project(proj, id, enabled);
    } else {
        switches.set(id, enabled);
    }
    switches.save(config_dir)
}

/// Selects a discovered copy without modifying either installation.
pub fn prefer_copy(config_dir: &Path, name: &str, path: &str) -> Result<(), CoreError> {
    prefer_copy_in(config_dir, None, name, path)
}

/// Selects a discovered copy, including project-scoped plugins under `project`.
pub fn prefer_copy_in(
    config_dir: &Path,
    project: Option<&Path>,
    name: &str,
    path: &str,
) -> Result<(), CoreError> {
    let catalog = PluginSources::standard(config_dir)
        .with_project(project.map(Path::to_path_buf))
        .load()
        .report();
    let valid = catalog
        .plugins
        .iter()
        .any(|p| p.name == name && (p.path == path || p.duplicates.iter().any(|d| d.path == path)));
    if !valid {
        return Err(CoreError::Config(
            "plugin copy is no longer available".into(),
        ));
    }
    let mut switches = state::Switches::load(config_dir);
    switches.prefer(name, path);
    switches.save(config_dir)
}

pub fn ignore_duplicates(config_dir: &Path, name: &str, ignored: bool) -> Result<(), CoreError> {
    let mut switches = state::Switches::load(config_dir);
    switches.ignore(name, ignored);
    switches.save(config_dir)
}

/// Drops a plugin's switch, for one that is no longer installed.
pub(crate) fn forget_switch(config_dir: &Path, id: &str) -> Result<(), CoreError> {
    let mut switches = state::Switches::load(config_dir);
    switches.forget(id);
    switches.save(config_dir)
}
