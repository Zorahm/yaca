//! Reviewable component declarations. Environment values and HTTP credentials
//! are deliberately omitted from the settings report.

use super::{
    hooks::{HookRun, PluginHook},
    PluginOrigin,
};
use super::{Plugin, PluginSummary};
use crate::lsp::LspServerSettings;
use crate::workspace::roots::plain;
use crate::{mcp::McpServerSettings, slash::SlashCommand};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PluginDuplicate {
    pub path: String,
    pub id: String,
    pub origin: PluginOrigin,
    pub message: String,
    pub ignored: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PluginContents {
    pub skills: Vec<String>,
    pub agents: Vec<PluginAgent>,
    pub commands: Vec<PluginCommand>,
    pub hooks: Vec<PluginHookSummary>,
    pub mcp_servers: Vec<PluginServer>,
    pub lsp_servers: Vec<PluginServer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PluginAgent {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PluginCommand {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PluginHookSummary {
    pub event: String,
    pub command: String,
    pub runner: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PluginServer {
    pub name: String,
    pub command: String,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn contents(
    root: &Path,
    namespace: &str,
    skill_dirs: &[PathBuf],
    agent_dirs: &[PathBuf],
    commands: &[SlashCommand],
    servers: &BTreeMap<String, McpServerSettings>,
    lsp_servers: &BTreeMap<String, LspServerSettings>,
    hooks: &[PluginHook],
) -> PluginContents {
    let mut skills: Vec<String> = Vec::new();
    for dir in skill_dirs {
        if dir.join(crate::skills::catalog::FILE).is_file() {
            if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                if !name.starts_with('.') {
                    skills.push(name.to_string());
                }
            }
            continue;
        }
        if let Ok(read) = std::fs::read_dir(dir) {
            for entry in read.flatten() {
                if entry.path().join(crate::skills::catalog::FILE).is_file() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.') {
                        skills.push(name);
                    }
                }
            }
        }
    }
    skills.sort();
    skills.dedup();
    let agents: Vec<PluginAgent> =
        crate::agents::plugin_agent_summaries(agent_dirs, root, namespace)
            .into_iter()
            .map(|(name, description)| PluginAgent { name, description })
            .collect();
    let replace_root = |s: &str| s.replace(&crate::workspace::roots::plain(root), "${PLUGIN_ROOT}");
    PluginContents {
        skills,
        agents,
        commands: commands
            .iter()
            .map(|c| PluginCommand {
                name: c.name.clone(),
                description: c.description.clone(),
            })
            .collect(),
        hooks: hooks
            .iter()
            .map(|h| {
                let (command, runner) = match &h.run {
                    HookRun::Shell {
                        command,
                        powershell,
                    } => (
                        command.clone(),
                        if *powershell { "PowerShell" } else { "bash" },
                    ),
                    HookRun::Exec { program, args } => (
                        format!(
                            "{program} {}",
                            args.iter()
                                .map(|a| format!("{a:?}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                        "exec",
                    ),
                };
                PluginHookSummary {
                    event: h.event.name().into(),
                    command: replace_root(&command),
                    runner: runner.into(),
                }
            })
            .collect(),
        mcp_servers: servers
            .iter()
            .map(|(name, s)| PluginServer {
                name: name.clone(),
                command: replace_root(&s.url.clone().unwrap_or_else(|| {
                    format!(
                        "{} {}",
                        s.command.as_deref().unwrap_or_default(),
                        s.args
                            .iter()
                            .map(|a| format!("{a:?}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                    .trim()
                    .to_string()
                })),
            })
            .collect(),
        lsp_servers: lsp_servers
            .iter()
            .map(|(name, s)| {
                let args = s
                    .args
                    .iter()
                    .map(|a| format!("{a:?}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                let cmd = if args.is_empty() {
                    s.command.clone()
                } else {
                    format!("{} {args}", s.command)
                };
                PluginServer {
                    name: name.clone(),
                    command: replace_root(&cmd),
                }
            })
            .collect(),
    }
}

pub(super) fn summary(p: &Plugin) -> PluginSummary {
    let contents = contents(
        &p.root,
        &p.name,
        &p.skill_dirs,
        &p.agent_dirs,
        &p.commands,
        &p.mcp_servers,
        &p.lsp_servers,
        &p.hooks,
    );
    PluginSummary {
        id: p.id.clone(),
        name: p.name.clone(),
        version: p.version.clone(),
        description: p.description.clone(),
        origin: p.origin,
        scope: p.scope,
        source: p.source.clone(),
        format: p.format,
        enabled: p.enabled,
        path: plain(&p.root),
        skills: contents.skills.len() as u32,
        agents: contents.agents.len() as u32,
        commands: p.commands.len() as u32,
        mcp_servers: p.mcp_servers.len() as u32,
        lsp_servers: p.lsp_servers.len() as u32,
        hooks: p.hooks.len() as u32,
        notes: p.notes.clone(),
        contents,
        duplicates: Vec::new(),
    }
}
