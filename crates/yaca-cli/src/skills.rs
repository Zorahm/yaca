//! `yaca skills`: list, install (`npx skills add`-style), update, remove, and
//! search Agent Skills.

use std::path::Path;

use anyhow::Result;
use clap::Subcommand;
use yaca_core::provider::registry;
use yaca_core::skills::install::{self, SkillInstallScope};
use yaca_core::skills::{self, SkillRoots, SkillScope};

#[derive(Subcommand, Debug)]
pub enum Action {
    /// Install one or more skills from `owner/repo`, `owner/repo@skill`, a
    /// GitHub/GitLab URL (including `/tree/branch/path`), a well-known domain,
    /// a local folder, or a pasted `npx skills add ...` command.
    Add {
        source: String,
        /// Specific skill name(s) to install from a multi-skill repository.
        #[arg(long = "skill", short = 's')]
        skills: Vec<String>,
        /// Install globally for all projects instead of the current project.
        #[arg(long, short = 'g')]
        global: bool,
        /// Install all discovered skills without filtering.
        #[arg(long)]
        all: bool,
    },
    /// List skills installed through Yaca (with their sources).
    Installed,
    /// Remove a skill installed through Yaca.
    Remove {
        name: String,
        /// Remove from the global user folder instead of the current project.
        #[arg(long, short = 'g')]
        global: bool,
    },
    /// Update one Yaca-installed skill, or all of them.
    Update {
        name: Option<String>,
        #[arg(long, short = 'g')]
        global: bool,
    },
    /// Search the public `skills.sh` directory.
    Find {
        query: String,
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
}

fn resolve_managed_scope(global: bool) -> SkillInstallScope {
    if global {
        SkillInstallScope::User
    } else {
        SkillInstallScope::Project
    }
}

pub fn run(project: &Path, action: Option<Action>) -> Result<()> {
    let config_dir = registry::config_dir()?;
    match action {
        Some(Action::Add {
            source,
            skills,
            global,
            all,
        }) => {
            let scope = if global {
                Some(SkillInstallScope::User)
            } else {
                None
            };
            let explicit = if all { vec!["*".into()] } else { skills };
            let outcome = install::add(&config_dir, Some(project), &source, &explicit, scope)?;
            for s in &outcome.installed {
                let scope_str = match s.scope {
                    SkillInstallScope::User => "global",
                    SkillInstallScope::Project => "project",
                };
                println!("Installed {} ({scope_str}) from {}", s.name, s.source);
                println!("  {}", s.path);
            }
            for skipped in &outcome.skipped {
                println!("Skipped: {skipped}");
            }
            return Ok(());
        }
        Some(Action::Installed) => {
            let list = install::list_installed(&config_dir, Some(project));
            if list.is_empty() {
                println!("No skills installed through Yaca.");
            }
            for s in &list {
                let scope = match s.scope {
                    SkillInstallScope::User => "global",
                    SkillInstallScope::Project => "project",
                };
                println!("{} ({scope}) — {}", s.name, s.source);
                println!("  {}", s.description);
                println!("  {}", s.path);
            }
            return Ok(());
        }
        Some(Action::Remove { name, global }) => {
            let scope = resolve_managed_scope(global);
            install::remove_installed(&config_dir, Some(project), &name, scope)?;
            println!("Removed skill {name}.");
            return Ok(());
        }
        Some(Action::Update { name, global }) => {
            let outcomes = match name {
                Some(n) => {
                    let scope = resolve_managed_scope(global);
                    vec![(
                        n.clone(),
                        install::update_installed(&config_dir, Some(project), &n, scope),
                    )]
                }
                None if global => install::list_installed(&config_dir, None)
                    .into_iter()
                    .filter(|s| s.scope == SkillInstallScope::User)
                    .map(|s| {
                        let res = install::update_installed(
                            &config_dir,
                            None,
                            &s.name,
                            SkillInstallScope::User,
                        );
                        (s.name, res)
                    })
                    .collect(),
                None => install::update_all(&config_dir, Some(project)),
            };
            if outcomes.is_empty() {
                println!("No skills installed through Yaca.");
            }
            let mut failures = 0usize;
            for (name, outcome) in outcomes {
                match outcome {
                    Ok(o) if o.changed => println!("{name}: updated"),
                    Ok(_) => println!("{name}: no changes"),
                    Err(e) => {
                        eprintln!("{name}: {e}");
                        failures += 1;
                    }
                }
            }
            if failures > 0 {
                anyhow::bail!("{failures} skill update(s) failed");
            }
            return Ok(());
        }
        Some(Action::Find { query, limit }) => {
            let hits = install::search_skills_sh(&query, limit)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if hits.is_empty() {
                println!("No skills found for \"{query}\".");
            }
            for hit in &hits {
                let installs = hit
                    .installs
                    .map(|n| format!(" ({n} installs)"))
                    .unwrap_or_default();
                println!("{} — {}{installs}", hit.name, hit.install_spec);
                if let Some(d) = &hit.description {
                    println!("  {d}");
                }
            }
            return Ok(());
        }
        None => {}
    }

    let plugins = yaca_core::plugin::PluginSources::standard(&config_dir)
        .with_project(Some(project.to_path_buf()))
        .load()
        .enabled();
    let user = skills::user_dirs(&config_dir);
    // The list says what a session would see, and a session installs the
    // bundled office skills first.
    if let Some(first) = user.first() {
        if let Err(why) = skills::bundled::install(first) {
            eprintln!("warning: {why}");
        }
    }
    let report = SkillRoots::new(project, user)
        .with_plugins(&plugins)
        .scan()
        .report();

    if report.skills.is_empty() {
        println!("No skills.");
    }
    for skill in &report.skills {
        let scope = match skill.scope {
            SkillScope::Project => "project",
            SkillScope::User => "yours",
            SkillScope::Plugin => "plugin",
        };
        let mut marks = Vec::new();
        if !skill.model_invocable {
            marks.push("/ only");
        }
        if !skill.user_invocable {
            marks.push("not in the menu");
        }
        let marks = if marks.is_empty() {
            String::new()
        } else {
            format!(" [{}]", marks.join(", "))
        };
        println!("{} ({scope}){marks}", skill.name);
        println!("  {}", skill.description);
        println!("  {}", skill.path);
    }

    if !report.diagnostics.is_empty() {
        println!();
        for d in &report.diagnostics {
            let what = if d.skipped { "skipped" } else { "warning" };
            println!("{what}: {} — {}", d.path, d.message);
        }
    }
    Ok(())
}
