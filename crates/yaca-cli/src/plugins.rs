//! `yaca plugins`: what a new chat would load, the switches, and installing.
//!
//! The same sources the window reads — Yaca's own plugin folder, what Yaca
//! installed, what Claude Code installed — so a plugin turned off here is off
//! there too.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use yaca_core::plugin::install::marketplace::MarketplaceOrigin;
use yaca_core::plugin::install::{CatalogEntry, Installer};
use yaca_core::plugin::{
    self, PluginFormat, PluginOrigin, PluginScope, PluginSources, PluginSummary,
};
use yaca_core::provider::registry;
use yaca_core::skills::install::SkillInstallScope;

#[derive(Subcommand, Debug)]
pub enum Action {
    /// The marketplaces plugins are installed from.
    Marketplace {
        #[command(subcommand)]
        action: Market,
    },
    /// What a marketplace offers, narrowed by a word in the name or description.
    Browse {
        marketplace: String,
        query: Option<String>,
    },
    /// Search across all fetched marketplaces.
    Discover { query: Option<String> },
    /// Inspect any repository, URL, folder, `plugin@marketplace`, or pasted command
    /// (`npx skills add ...`, `/plugin ...`) and print staged review JSON.
    Inspect { input: String },
    /// Confirm installing a staged plugin from `inspect`.
    ConfirmPlugin {
        token: String,
        #[arg(long, default_value = "user")]
        scope: String,
        #[arg(long)]
        add_marketplace: bool,
    },
    /// Confirm adding a staged marketplace from `inspect`.
    ConfirmMarketplace { token: String },
    /// Confirm installing staged skills from `inspect`.
    ConfirmSkills {
        token: String,
        #[arg(long = "skill")]
        skills: Vec<String>,
        #[arg(long, default_value = "user")]
        scope: String,
    },
    /// Install `plugin@marketplace`, or a plugin from a folder, `owner/repo`,
    /// git URL, or single-plugin marketplace repository. Installed plugins are on.
    Install {
        target: String,
        #[arg(long, default_value = "user")]
        scope: String,
    },
    /// Fetch an installed plugin again, or all of them.
    Update { id: Option<String> },
    /// Remove a plugin Yaca installed. Its PLUGIN_DATA is kept.
    Uninstall { id: String },
    /// Stage a catalog plugin and print its executable components for review.
    Preview { id: String },
    /// Install exactly the package staged by `preview`.
    Confirm {
        token: String,
        #[arg(long, default_value = "user")]
        scope: String,
    },
    /// Discard a staged package without installing it.
    Cancel { token: String },
    /// Choose one discovered installation of a plugin by its reported path.
    Prefer { name: String, path: String },
    /// Hide or restore duplicate warnings for a plugin.
    IgnoreDuplicates {
        name: String,
        #[arg(long)]
        restore: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum Market {
    List,
    /// A folder, `owner/repo` on GitHub, a git address, or a `marketplace.json` URL.
    Add { source: String },
    Remove { name: String },
    /// Fetch one marketplace again, or all that were fetched before.
    Update { name: Option<String> },
}

fn parse_scope(raw: &str) -> Result<PluginScope> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "user" | "global" => Ok(PluginScope::User),
        "project" | "local" => Ok(PluginScope::Project),
        other => bail!("unknown scope \"{other}\" (expected user or project)"),
    }
}

fn parse_skill_scope(raw: &str) -> Result<SkillInstallScope> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "user" | "global" => Ok(SkillInstallScope::User),
        "project" | "local" => Ok(SkillInstallScope::Project),
        other => bail!("unknown scope \"{other}\" (expected user or project)"),
    }
}

pub fn run(
    project: &Path,
    action: Option<Action>,
    enable: Option<String>,
    disable: Option<String>,
) -> Result<()> {
    let config_dir = registry::config_dir()?;
    let installer = Installer::standard(&config_dir);
    let project_opt = Some(project);
    match action {
        None => {}
        Some(Action::Inspect { input }) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&installer.inspect(&input, project_opt)?)?
            );
            return Ok(());
        }
        Some(Action::ConfirmPlugin {
            token,
            scope,
            add_marketplace,
        }) => {
            let scope = parse_scope(&scope)?;
            print_plugin(&installer.confirm_plugin(&token, scope, project_opt, add_marketplace)?);
            return Ok(());
        }
        Some(Action::ConfirmMarketplace { token }) => {
            let m = installer.confirm_marketplace(&token)?;
            println!("Added {}: plugins {}", m.name, m.plugins.unwrap_or(0));
            return Ok(());
        }
        Some(Action::ConfirmSkills {
            token,
            skills,
            scope,
        }) => {
            let scope = parse_skill_scope(&scope)?;
            let outcome = installer.confirm_skills(&token, &skills, scope, project_opt)?;
            for s in &outcome.installed {
                println!("Installed skill {} → {}", s.name, s.path);
            }
            return Ok(());
        }
        Some(Action::Discover { query }) => {
            let entries = installer.discover_catalog(project_opt);
            print_catalog(&entries, query.as_deref());
            return Ok(());
        }
        Some(Action::Preview { id }) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&installer.preview_for_project(&id, project_opt)?)?
            );
            return Ok(());
        }
        Some(Action::Confirm { token, scope }) => {
            let scope = parse_scope(&scope)?;
            print_plugin(&installer.install_preview_with_scope(&token, scope, project_opt)?);
            return Ok(());
        }
        Some(Action::Cancel { token }) => {
            installer.discard_preview(&token)?;
            return Ok(());
        }
        Some(Action::Prefer { name, path }) => {
            plugin::prefer_copy_in(&config_dir, project_opt, &name, &path)?;
        }
        Some(Action::IgnoreDuplicates { name, restore }) => {
            plugin::ignore_duplicates(&config_dir, &name, !restore)?;
        }
        Some(Action::Marketplace { action }) => return market(&installer, project_opt, action),
        Some(Action::Browse { marketplace, query }) => {
            let entries = installer.catalog_for_project(&marketplace, project_opt)?;
            print_catalog(&entries, query.as_deref());
            return Ok(());
        }
        Some(Action::Install { target, scope }) => {
            let scope = parse_scope(&scope)?;
            let summary = install(&installer, &target, scope, project_opt)?;
            println!("Installed and enabled:");
            print_plugin(&summary);
            return Ok(());
        }
        Some(Action::Update { id }) => {
            let outcomes = match id {
                Some(id) => vec![(id.clone(), installer.update(&id))],
                None => installer.update_all(),
            };
            if outcomes.is_empty() {
                println!("Nothing was installed through Yaca.");
            }
            let mut failures = 0usize;
            for (id, outcome) in outcomes {
                match outcome {
                    Ok(o) if o.changed => println!("{id}: {} → {}", o.from, o.to),
                    Ok(_) => println!("{id}: no changes"),
                    Err(e) => {
                        eprintln!("{id}: {e}");
                        failures += 1;
                    }
                }
            }
            if failures > 0 {
                bail!("{failures} plugin update(s) failed");
            }
            return Ok(());
        }
        Some(Action::Uninstall { id }) => {
            installer.uninstall(&id)?;
            println!("Removed {id}. Its data was kept in plugin-data.");
            return Ok(());
        }
    }

    let sources = PluginSources::standard(&config_dir).with_project(Some(project.to_path_buf()));
    for (id, on) in [(enable, true), (disable, false)] {
        if let Some(id) = id {
            if sources.load().get(&id).is_none() {
                bail!("no plugin {id}; list them with yaca plugins");
            }
            plugin::set_enabled_in(&config_dir, Some(project), &id, on)?;
        }
    }

    let report = sources.load().report();
    if report.plugins.is_empty() {
        println!("No plugins.");
    }
    for p in &report.plugins {
        print_plugin(p);
    }
    if !report.diagnostics.is_empty() {
        println!();
        for d in &report.diagnostics {
            println!("not loaded: {} — {}", d.path, d.message);
        }
    }
    Ok(())
}

/// `plugin@marketplace` when the part after `@` is a marketplace on the list;
/// anything else is an address (`git@github.com:…` has an `@` too).
fn install(
    installer: &Installer,
    target: &str,
    scope: PluginScope,
    project: Option<&Path>,
) -> Result<PluginSummary> {
    let is_entry = target.rsplit_once('@').is_some_and(|(_, m)| {
        installer
            .marketplaces_for_project(project)
            .iter()
            .any(|k| k.name == m)
    });
    let summary = if is_entry {
        installer.install_scoped(target, scope, project)
    } else {
        installer.install_from_scoped(target, scope, project)
    };
    summary.map_err(|e| anyhow!(e))
}

fn market(installer: &Installer, project: Option<&Path>, action: Market) -> Result<()> {
    match action {
        Market::List => {
            for m in installer.marketplaces_for_project(project) {
                let origin = match m.origin {
                    MarketplaceOrigin::Builtin => "built-in",
                    MarketplaceOrigin::ClaudeCode => "from Claude Code",
                    MarketplaceOrigin::Project => "project",
                    MarketplaceOrigin::Own => "yours",
                };
                let state = match (m.fetched, m.plugins, &m.error) {
                    (_, _, Some(e)) => format!("error: {e}"),
                    (true, Some(n), _) => format!("plugins: {n}"),
                    _ => "not loaded yet".to_string(),
                };
                println!("{} ({origin}) — {}, {state}", m.name, m.source);
            }
        }
        Market::Add { source } => {
            let m = installer.add_marketplace(&source)?;
            println!("Added {}: plugins {}", m.name, m.plugins.unwrap_or(0));
        }
        Market::Remove { name } => {
            installer.remove_marketplace_for_project(&name, project)?;
            println!("Removed {name}.");
        }
        Market::Update { name } => {
            let names: Vec<String> = match name {
                Some(n) => vec![n],
                None => installer
                    .marketplaces_for_project(project)
                    .into_iter()
                    .filter(|m| m.fetched)
                    .map(|m| m.name)
                    .collect(),
            };
            let mut failures = 0usize;
            for name in names {
                match installer.refresh_marketplace_for_project(&name, project) {
                    Ok(m) => println!("{}: plugins {}", m.name, m.plugins.unwrap_or(0)),
                    Err(e) => {
                        eprintln!("{name}: {e}");
                        failures += 1;
                    }
                }
            }
            if failures > 0 {
                bail!("{failures} marketplace update(s) failed");
            }
        }
    }
    Ok(())
}

fn print_catalog(entries: &[CatalogEntry], query: Option<&str>) {
    let query = query.map(str::to_lowercase);
    let matches = |e: &CatalogEntry| {
        query.as_deref().is_none_or(|q| {
            e.name.to_lowercase().contains(q)
                || e.description
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(q)
                || e.category
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(q)
        })
    };
    for e in entries.iter().filter(|e| matches(e)) {
        let state = match (&e.installed, &e.unavailable) {
            (Some(v), _) => format!(" [installed {v}]"),
            (None, Some(why)) => format!(" [{why}]"),
            _ => String::new(),
        };
        let cat = e
            .category
            .as_deref()
            .map(|c| format!(" ({c})"))
            .unwrap_or_default();
        println!("{}{cat}{state}", e.id);
        if let Some(d) = &e.description {
            println!("  {d}");
        }
    }
}

fn print_plugin(p: &PluginSummary) {
    let state = if p.enabled { "on" } else { "off" };
    let origin = match p.origin {
        PluginOrigin::Yaca => "plugins folder",
        PluginOrigin::Marketplace => "installed by Yaca",
        PluginOrigin::ClaudeCode => "Claude Code",
    };
    let scope = match p.scope {
        PluginScope::User => "user",
        PluginScope::Project => "project",
    };
    let format = match p.format {
        PluginFormat::Claude => "Claude format",
        PluginFormat::AgentPlugins => "Agent Plugins",
    };
    let version = p
        .version
        .as_deref()
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    println!("[{state}] {}{version} ({origin}, {scope}, {format})", p.id);
    if let Some(d) = &p.description {
        println!("  {d}");
    }
    println!(
        "  skills {}, agents {}, commands {}, MCP servers {}, LSP servers {}, hooks {}",
        p.skills, p.agents, p.commands, p.mcp_servers, p.lsp_servers, p.hooks
    );
    if let Some(src) = &p.source {
        println!("  source: {src}");
    }
    println!("  {}", p.path);
    for note in &p.notes {
        println!("  warning: {note}");
    }
    for duplicate in &p.duplicates {
        if !duplicate.ignored {
            println!("  duplicate: {} ({:?})", duplicate.path, duplicate.origin);
        }
    }
}
