//! Installing, updating, and removing Agent Skills (`SKILL.md` packages) in
//! the style of `npx skills add`, plus searching `skills.sh`.

pub mod discover;
pub mod registry;
pub mod search;
pub mod well_known;

use std::path::{Path, PathBuf};

use serde::Serialize;
use ts_rs::TS;

use crate::error::CoreError;
use crate::plugin::contained;
use crate::plugin::install::git;
use crate::plugin::install::registry::content_hash;
use crate::plugin::install::source::{parse_input, SourceLocation};
use discover::{discover, is_installable_skill_name, DiscoveredSkill};
use registry::{
    remove_skill_dir, scope_dirs, to_summary, InstalledSkillRecord, SkillRegistry,
};

pub use registry::{InstalledSkillSummary, SkillInstallScope, SkillSourceOrigin};
pub use search::{search_skills_sh, RemoteSkillHit};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SkillInstallOutcome {
    pub installed: Vec<InstalledSkillSummary>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SkillUpdateOutcome {
    pub name: String,
    pub scope: SkillInstallScope,
    pub changed: bool,
    pub from_revision: Option<String>,
    pub to_revision: Option<String>,
}

fn err(msg: impl Into<String>) -> CoreError {
    CoreError::Config(msg.into())
}

/// Lists Yaca-managed skills installed globally (and in `project` when given).
pub fn list_installed(config_dir: &Path, project: Option<&Path>) -> Vec<InstalledSkillSummary> {
    let mut out = Vec::new();
    if let Some(proj) = project {
        let meta = crate::project::dir(proj);
        for rec in SkillRegistry::load(&meta).skills.values() {
            if rec.path.is_dir() {
                out.push(to_summary(rec, SkillInstallScope::Project));
            }
        }
    }
    for rec in SkillRegistry::load(config_dir).skills.values() {
        if rec.path.is_dir() {
            out.push(to_summary(rec, SkillInstallScope::User));
        }
    }
    out
}

/// Installs selected skills from an already-fetched staging directory `source_root`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn install_from_staged(
    config_dir: &Path,
    project: Option<&Path>,
    source_root: &Path,
    discovered: &[DiscoveredSkill],
    selected: &[String],
    scope: SkillInstallScope,
    origin: &SkillSourceOrigin,
    revision: Option<String>,
) -> Result<SkillInstallOutcome, CoreError> {
    let (meta_dir, skills_root) = scope_dirs(config_dir, project, scope)?;
    let canon_source =
        std::fs::canonicalize(source_root).map_err(|e| err(format!("source unreadable: {e}")))?;
    std::fs::create_dir_all(&skills_root)
        .map_err(|e| err(format!("cannot create {}: {e}", skills_root.display())))?;

    let mut reg = SkillRegistry::load_strict(&meta_dir)?;
    let mut installed = Vec::new();
    let mut skipped = Vec::new();

    let chosen: Vec<&DiscoveredSkill> = if selected.is_empty() {
        discovered.iter().collect()
    } else {
        let mut matched = Vec::new();
        for want in selected {
            if let Some(found) = discovered.iter().find(|s| matches_skill_filter(s, want)) {
                if !matched.iter().any(|m: &&DiscoveredSkill| m.name == found.name) {
                    matched.push(found);
                }
            } else {
                skipped.push(want.clone());
            }
        }
        matched
    };

    if chosen.is_empty() {
        return Err(err("no matching skills selected to install"));
    }

    struct StagedSwap {
        target: PathBuf,
        staging_copy: PathBuf,
        backup: Option<PathBuf>,
        record: InstalledSkillRecord,
    }

    let mut prepared: Vec<StagedSwap> = Vec::new();
    for skill in chosen {
        if !is_installable_skill_name(&skill.name) {
            skipped.push(skill.name.clone());
            continue;
        }
        let from_dir = if skill.rel_path == "." {
            canon_source.clone()
        } else {
            let Some(inside) = contained(&canon_source, &canon_source.join(&skill.rel_path)) else {
                skipped.push(skill.name.clone());
                continue;
            };
            inside
        };
        let target = skills_root.join(&skill.name);
        let staging_copy = skills_root.join(format!(".staging-{}", uuid::Uuid::new_v4().simple()));
        if let Err(why) = git::copy_tree(&from_dir, &staging_copy) {
            git::remove_tree(&staging_copy);
            for item in prepared {
                git::remove_tree(&item.staging_copy);
            }
            return Err(err(format!("cannot copy skill «{}»: {why}", skill.name)));
        }
        let hash = content_hash(&staging_copy);
        let record = InstalledSkillRecord {
            name: skill.name.clone(),
            description: skill.description.clone(),
            path: target.clone(),
            source: origin.clone(),
            skill_path: skill.rel_path.clone(),
            revision: revision.clone(),
            content: hash,
            installed_at: now(),
        };
        prepared.push(StagedSwap {
            target,
            staging_copy,
            backup: None,
            record,
        });
    }

    let rollback = |swaps: Vec<StagedSwap>| {
        for item in swaps.into_iter().rev() {
            if item.staging_copy.exists() {
                git::remove_tree(&item.staging_copy);
            } else {
                git::remove_tree(&item.target);
            }
            if let Some(bkp) = item.backup {
                let _ = std::fs::rename(bkp, &item.target);
            }
        }
    };

    for idx in 0..prepared.len() {
        let target = prepared[idx].target.clone();
        if target.exists() {
            let bkp = skills_root.join(format!(".backup-{}", uuid::Uuid::new_v4().simple()));
            if let Err(e) = std::fs::rename(&target, &bkp) {
                rollback(prepared);
                return Err(err(format!("cannot back up existing skill at {}: {e}", target.display())));
            }
            prepared[idx].backup = Some(bkp);
        }
        let staging_copy = prepared[idx].staging_copy.clone();
        if let Err(e) = std::fs::rename(&staging_copy, &target) {
            let name = prepared[idx].record.name.clone();
            rollback(prepared);
            return Err(err(format!("cannot move skill «{name}» into place: {e}")));
        }
    }

    for item in &prepared {
        installed.push(to_summary(&item.record, scope));
        reg.skills.insert(item.record.name.clone(), item.record.clone());
    }
    if let Err(e) = reg.save(&meta_dir) {
        rollback(prepared);
        return Err(e);
    }
    for item in prepared {
        if let Some(bkp) = item.backup {
            remove_skill_dir(&skills_root, &bkp);
        }
    }
    Ok(SkillInstallOutcome { installed, skipped })
}

/// Installs skills directly from a source string (e.g. `owner/repo`,
/// `owner/repo@skill`, `npx skills add ...`, GitHub URL, well-known host, or folder).
pub fn add(
    config_dir: &Path,
    project: Option<&Path>,
    raw_input: &str,
    explicit_skills: &[String],
    scope_override: Option<SkillInstallScope>,
) -> Result<SkillInstallOutcome, CoreError> {
    let parsed = parse_input(raw_input).map_err(err)?;
    let mut filter_skills = parsed.skills.clone();
    for s in explicit_skills {
        if s == "*" {
            filter_skills.clear();
            break;
        }
        if !filter_skills.contains(s) {
            filter_skills.push(s.clone());
        }
    }
    let scope = scope_override.unwrap_or_else(|| match parsed.global {
        Some(true) => SkillInstallScope::User,
        Some(false) if project.is_some() => SkillInstallScope::Project,
        _ => {
            if project.is_some() {
                SkillInstallScope::Project
            } else {
                SkillInstallScope::User
            }
        }
    });

    let staging = config_dir
        .join(crate::plugin::install::CACHE_DIR)
        .join(format!(".skills-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&staging).map_err(|e| err(e.to_string()))?;

    let result = (|| {
        let (root, origin, revision) = fetch_location(&parsed.location, &staging)?;
        let include_internal = !filter_skills.is_empty();
        let discovered = discover(&root, include_internal);
        if discovered.is_empty() {
            return Err(err("no SKILL.md files found at the given source"));
        }
        install_from_staged(
            config_dir,
            project,
            &root,
            &discovered,
            &filter_skills,
            scope,
            &origin,
            revision,
        )
    })();

    git::remove_tree(&staging);
    result
}

/// Removes a Yaca-managed skill and deletes its folder under `<config>/skills/`
/// or `<project>/.yaca/skills/`.
pub fn remove_installed(
    config_dir: &Path,
    project: Option<&Path>,
    name: &str,
    scope: SkillInstallScope,
) -> Result<(), CoreError> {
    if !is_installable_skill_name(name) {
        return Err(err(format!("invalid skill name «{name}»")));
    }
    let (meta_dir, skills_root) = scope_dirs(config_dir, project, scope)?;
    let mut reg = SkillRegistry::load_strict(&meta_dir)?;
    let rec = reg
        .skills
        .remove(name)
        .ok_or_else(|| err(format!("skill «{name}» was not installed through Yaca")))?;
    reg.save(&meta_dir)?;
    remove_skill_dir(&skills_root, &rec.path);
    Ok(())
}

/// Re-fetches an installed skill from its recorded source and replaces it if changed.
pub fn update_installed(
    config_dir: &Path,
    project: Option<&Path>,
    name: &str,
    scope: SkillInstallScope,
) -> Result<SkillUpdateOutcome, CoreError> {
    let (meta_dir, _) = scope_dirs(config_dir, project, scope)?;
    let reg = SkillRegistry::load_strict(&meta_dir)?;
    let old = reg
        .skills
        .get(name)
        .cloned()
        .ok_or_else(|| err(format!("skill «{name}» was not installed through Yaca")))?;

    let staging = config_dir
        .join(crate::plugin::install::CACHE_DIR)
        .join(format!(".skill-upd-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&staging).map_err(|e| err(e.to_string()))?;

    let result = (|| {
        let (root, revision) = fetch_origin(&old.source, &staging)?;
        let discovered = discover(&root, true);
        let found = discovered
            .iter()
            .find(|s| s.name == old.name || s.rel_path == old.skill_path)
            .ok_or_else(|| err(format!("skill «{}» is no longer in {}", old.name, old.source.display())))?;
        install_from_staged(
            config_dir,
            project,
            &root,
            std::slice::from_ref(found),
            std::slice::from_ref(&found.name),
            scope,
            &old.source,
            revision,
        )?;
        let updated = SkillRegistry::load_strict(&meta_dir)?
            .skills
            .get(&found.name)
            .cloned()
            .ok_or_else(|| err("skill disappeared from registry during update"))?;
        Ok(SkillUpdateOutcome {
            name: updated.name,
            scope,
            changed: old.content != updated.content,
            from_revision: old.revision,
            to_revision: updated.revision,
        })
    })();

    git::remove_tree(&staging);
    result
}

/// Updates every Yaca-managed skill in user scope (and project scope if given).
pub fn update_all(
    config_dir: &Path,
    project: Option<&Path>,
) -> Vec<(String, Result<SkillUpdateOutcome, CoreError>)> {
    let items = list_installed(config_dir, project);
    items
        .into_iter()
        .map(|s| {
            let key = s.name.clone();
            let outcome = update_installed(config_dir, project, &s.name, s.scope);
            (key, outcome)
        })
        .collect()
}

pub(crate) fn fetch_location(
    location: &SourceLocation,
    staging: &Path,
) -> Result<(PathBuf, SkillSourceOrigin, Option<String>), CoreError> {
    match location {
        SourceLocation::LocalDir { path } => {
            let dest = staging.join("source");
            git::copy_tree(path, &dest).map_err(err)?;
            let rev = git::head(path);
            Ok((dest, SkillSourceOrigin::LocalDir { path: path.clone() }, rev))
        }
        SourceLocation::Git {
            url,
            display,
            reference,
            subpath,
        } => {
            let origin = SkillSourceOrigin::Git {
                url: url.clone(),
                display: display.clone(),
                reference: reference.clone(),
                subpath: subpath.clone(),
            };
            let (dest, rev) = fetch_origin(&origin, staging)?;
            Ok((dest, origin, rev))
        }
        SourceLocation::WellKnown { url } => {
            let dest = staging.join("source");
            let resolved = well_known::fetch(url, &dest).map_err(err)?;
            Ok((dest, SkillSourceOrigin::WellKnown { url: resolved }, None))
        }
        SourceLocation::CatalogEntry { .. } => Err(err(
            "catalog entries (plugin@marketplace) are plugins, not standalone skills",
        )),
        SourceLocation::MarketplaceJson { .. } => Err(err(
            "a marketplace.json URL is a plugin marketplace, not a skills source",
        )),
    }
}

fn fetch_origin(
    origin: &SkillSourceOrigin,
    staging: &Path,
) -> Result<(PathBuf, Option<String>), CoreError> {
    match origin {
        SkillSourceOrigin::LocalDir { path } => {
            let dest = staging.join("source");
            git::copy_tree(path, &dest).map_err(err)?;
            Ok((dest, git::head(path)))
        }
        SkillSourceOrigin::Git {
            url,
            reference,
            subpath,
            ..
        } => {
            let download = staging.join("download");
            let commit = git::fetch(url, reference.as_deref(), &download).map_err(err)?;
            let root = std::fs::canonicalize(&download).map_err(|e| err(e.to_string()))?;
            let from = match subpath {
                Some(sub) if !sub.trim_start_matches("./").trim_start_matches('/').is_empty() => {
                    let clean = sub.trim_start_matches("./").trim_start_matches('/');
                    contained(&root, &root.join(clean))
                        .ok_or_else(|| err(format!("the repository has no directory «{sub}»")))?
                }
                _ => root,
            };
            let dest = staging.join("source");
            git::copy_tree(&from, &dest).map_err(err)?;
            Ok((dest, Some(commit)))
        }
        SkillSourceOrigin::WellKnown { url } => {
            let dest = staging.join("source");
            well_known::fetch(url, &dest).map_err(err)?;
            Ok((dest, None))
        }
    }
}

pub(crate) fn matches_skill_filter(skill: &DiscoveredSkill, want: &str) -> bool {
    let want = want.trim().trim_matches('/');
    skill.name.eq_ignore_ascii_case(want)
        || skill.rel_path.eq_ignore_ascii_case(want)
        || skill
            .rel_path
            .to_ascii_lowercase()
            .ends_with(&format!("/{}", want.to_ascii_lowercase()))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
