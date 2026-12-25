//! Converting loaded plugins into session-level specifications (MCP servers,
//! LSP servers, and slash commands).

use std::collections::BTreeMap;
use std::path::Path;

use super::{contained, Plugin, PluginFormat, PluginScope};
use crate::lsp::config::{LspServerSettings, ServerSpec as LspServerSpec};
use crate::mcp::{McpSource, PluginLaunch, ServerSpec as McpServerSpec};
use crate::slash::SlashCommand;
use crate::workspace::roots::plain;

/// The MCP servers of `plugins`, as the session declares them: each under
/// `plugin:<plugin>:<server>`, started from its plugin's root and with the
/// plugin's variables.
pub fn mcp_specs(plugins: &[Plugin]) -> Vec<McpServerSpec> {
    plugins
        .iter()
        .flat_map(|p| {
            p.mcp_servers
                .iter()
                .map(move |(name, settings)| McpServerSpec {
                    name: format!("plugin:{}:{name}", p.name),
                    source: McpSource::Plugin,
                    settings: settings.clone(),
                    plugin: Some(PluginLaunch {
                        root: p.root.clone(),
                        data: p.data.clone(),
                        // Agent Plugins §9: nothing but the two plugin variables
                        // is expanded; Claude Code expands the environment too.
                        expand_env: p.format == PluginFormat::Claude,
                    }),
                    app: None,
                    launch_error: None,
                    requires_project_trust: p.scope == PluginScope::Project,
                })
        })
        .collect()
}

/// The LSP servers of `plugins`, named `plugin:<plugin>:<server>`, with
/// `${CLAUDE_PLUGIN_ROOT}` / `${PLUGIN_ROOT}` / `${CLAUDE_PLUGIN_DATA}` /
/// `${PLUGIN_DATA}` expanded and relative `./` commands resolved inside the
/// plugin directory.
pub fn lsp_specs(plugins: &[Plugin]) -> Vec<LspServerSpec> {
    let mut out = Vec::new();
    for p in plugins {
        let root_text = plain(&p.root);
        let data_text = plain(&p.data);
        let expand = |s: &str| {
            s.replace("${CLAUDE_PLUGIN_ROOT}", &root_text)
                .replace("${PLUGIN_ROOT}", &root_text)
                .replace("${CLAUDE_PLUGIN_DATA}", &data_text)
                .replace("${PLUGIN_DATA}", &data_text)
        };
        for (name, raw) in &p.lsp_servers {
            let mut command = expand(&raw.command);
            let mut invalid = None;
            if let Some(rel) = command.strip_prefix("./").or_else(|| command.strip_prefix(".\\")) {
                match contained(&p.root, &p.root.join(rel)) {
                    Some(abs) => command = plain(&abs),
                    None => {
                        invalid = Some(format!(
                            "language server command «{}» points outside or is missing in plugin",
                            raw.command
                        ));
                    }
                }
            }
            let args: Vec<String> = raw.args.iter().map(|a| expand(a)).collect();
            let mut env: BTreeMap<String, String> = raw
                .env
                .iter()
                .map(|(k, v)| (k.clone(), expand(v)))
                .collect();
            env.entry("CLAUDE_PLUGIN_ROOT".into())
                .or_insert_with(|| root_text.clone());
            env.entry("PLUGIN_ROOT".into())
                .or_insert_with(|| root_text.clone());
            env.entry("CLAUDE_PLUGIN_DATA".into())
                .or_insert_with(|| data_text.clone());
            env.entry("PLUGIN_DATA".into())
                .or_insert_with(|| data_text.clone());
            let _ = std::fs::create_dir_all(&p.data);
            let extensions: Vec<String> = raw
                .extensions
                .iter()
                .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect();
            if invalid.is_none() && command.trim().is_empty() {
                invalid = Some("command is required".into());
            } else if invalid.is_none() && extensions.is_empty() {
                invalid = Some("extensions are required".into());
            }
            // Also resolve relative non-dot path when it exists inside plugin root.
            if invalid.is_none()
                && !Path::new(&command).is_absolute()
                && (command.contains('/') || command.contains('\\'))
            {
                if let Some(abs) = contained(&p.root, &p.root.join(&command)) {
                    command = plain(&abs);
                }
            }
            out.push(LspServerSpec {
                name: format!("plugin:{}:{name}", p.name),
                settings: LspServerSettings {
                    command,
                    args,
                    env,
                    extensions,
                    disabled: raw.disabled,
                },
                builtin: false,
                invalid,
            });
        }
    }
    out
}

/// The commands of `plugins`, in name order.
pub fn commands(plugins: &[Plugin]) -> Vec<SlashCommand> {
    let mut out: Vec<SlashCommand> = plugins
        .iter()
        .flat_map(|p| p.commands.iter().cloned())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
