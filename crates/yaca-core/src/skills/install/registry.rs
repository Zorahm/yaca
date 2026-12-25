//! Tracking skills installed by Yaca so they can be listed, updated, and
//! removed cleanly.
//!
//! User-scoped installs live in `<config_dir>/skills/<name>/` and are recorded
//! in `<config_dir>/installed_skills.json`.
//! Project-scoped installs live in `<project>/.yaca/skills/<name>/` and are
//! recorded in `<project>/.yaca/installed_skills.json`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::CoreError;
use crate::workspace::roots::plain;

pub const FILE: &str = "installed_skills.json";
pub const DIR: &str = "skills";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum SkillInstallScope {
    #[default]
    User,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SkillSourceOrigin {
    Git {
        url: String,
        display: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<String>,
    },
    WellKnown {
        url: String,
    },
    LocalDir {
        path: PathBuf,
    },
}

impl SkillSourceOrigin {
    pub fn display(&self) -> String {
        match self {
            SkillSourceOrigin::Git { display, .. } => display.clone(),
            SkillSourceOrigin::WellKnown { url } => url.clone(),
            SkillSourceOrigin::LocalDir { path } => plain(path),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstalledSkillRecord {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub source: SkillSourceOrigin,
    /// Relative path of this skill inside the fetched source (`"."` for root).
    pub skill_path: String,
    #[serde(default)]
    pub revision: Option<String>,
    pub content: String,
    pub installed_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct SkillRegistry {
    #[serde(default)]
    pub skills: BTreeMap<String, InstalledSkillRecord>,
}

/// Summary of a Yaca-managed installed skill for CLI and desktop UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSkillSummary {
    pub name: String,
    pub description: String,
    pub scope: SkillInstallScope,
    pub source: String,
    pub path: String,
    pub revision: Option<String>,
    #[ts(type = "number")]
    pub installed_at: u64,
}

impl SkillRegistry {
    pub(super) fn load(base_dir: &Path) -> Self {
        std::fs::read_to_string(base_dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Reads `installed_skills.json` strictly so corrupt or unreadable files
    /// fail loudly instead of being overwritten with an empty registry.
    pub(super) fn load_strict(base_dir: &Path) -> Result<Self, CoreError> {
        let path = base_dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| CoreError::Config(format!("{} could not be parsed: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    pub(super) fn save(&self, base_dir: &Path) -> Result<(), CoreError> {
        std::fs::create_dir_all(base_dir).map_err(|e| {
            CoreError::Config(format!("cannot create {}: {e}", base_dir.display()))
        })?;
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| CoreError::Config(e.to_string()))?;
        let dest = base_dir.join(FILE);
        let temp = base_dir.join(format!(".{FILE}.{}.tmp", uuid::Uuid::new_v4().simple()));
        if let Err(e) = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, &dest)) {
            let _ = std::fs::remove_file(&temp);
            return Err(CoreError::Config(format!(
                "cannot write {}: {e}",
                plain(&dest)
            )));
        }
        Ok(())
    }
}

pub(super) fn scope_dirs(
    config_dir: &Path,
    project: Option<&Path>,
    scope: SkillInstallScope,
) -> Result<(PathBuf, PathBuf), CoreError> {
    match scope {
        SkillInstallScope::User => Ok((config_dir.to_path_buf(), config_dir.join(DIR))),
        SkillInstallScope::Project => {
            let proj = project.ok_or_else(|| {
                CoreError::Config("project scope requires an active project".into())
            })?;
            let meta = crate::project::dir(proj);
            Ok((meta.clone(), meta.join(DIR)))
        }
    }
}

pub(super) fn remove_skill_dir(skills_root: &Path, target: &Path) {
    if !target.starts_with(skills_root)
        || target == skills_root
        || target
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return;
    }
    let (Ok(canon_root), Ok(canon_target)) = (
        std::fs::canonicalize(skills_root),
        std::fs::canonicalize(target),
    ) else {
        return;
    };
    if canon_target.starts_with(&canon_root) && canon_target != canon_root {
        crate::plugin::install::git::remove_tree(&canon_target);
    }
}

pub(super) fn to_summary(
    rec: &InstalledSkillRecord,
    scope: SkillInstallScope,
) -> InstalledSkillSummary {
    InstalledSkillSummary {
        name: rec.name.clone(),
        description: rec.description.clone(),
        scope,
        source: rec.source.display(),
        path: plain(&rec.path),
        revision: rec.revision.clone(),
        installed_at: rec.installed_at,
    }
}
