//! Settings that outlive any one project (§10).
//!
//! Not `.yaca/settings.json`. That file lives inside a project and the core
//! reads it; this one answers questions asked before any project is known —
//! which projects the window knows about, what the window looks like — so it
//! lives in the OS config directory instead. The provider list is at this
//! level too, in its own file, because the core reads that one (§10).
//!
//! A file that does not parse is dropped rather than fatal, and that is the
//! opposite of what the core does with project settings. The core stops a
//! session on a broken `.yaca/settings.json` because a typo there silently
//! cancels a permission rule the human believes is in force. Nothing here is
//! load-bearing: losing this file costs a list of remembered paths and a
//! theme, and both are one click to set again.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::prefs::Preferences;
use crate::startup::Startup;

const FILE: &str = "settings.json";
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    /// Projects the sidebar knows about, most recently opened first.
    projects: Vec<PathBuf>,
    project_details: BTreeMap<PathBuf, crate::project_entries::ProjectDetails>,
    /// What the field above used to be: one remembered project, back when the
    /// shell held one at a time. Read once on load and folded into the list,
    /// never written again — an update should not cost the human the project
    /// they were working in.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_project: Option<PathBuf>,
    /// Theme, density, language, notifications (§10).
    prefs: Preferences,
    /// The last mode, model and effort picked on the home screen: what the
    /// next new chat starts with, over the project's own settings (see
    /// [`crate::startup`]).
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    last_startup: Option<Startup>,
}

/// A remembered choice a later build no longer reads — a mode renamed, an
/// effort gone — is dropped on its own. Failing on it would drop the whole
/// file, and the list of projects with it, for the sake of one convenience.
fn lenient<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Startup>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).ok())
}

impl AppSettings {
    pub fn load(dir: &Path) -> Self {
        Self::load_strict(dir).unwrap_or_default()
    }

    /// Reads `settings.json`, returning defaults only when missing (`NotFound`).
    /// Read/sharing/JSON errors propagate so RMW callers never overwrite valid settings.
    pub fn load_strict(dir: &Path) -> io::Result<Self> {
        let mut settings: AppSettings = match fs::read_to_string(dir.join(FILE)) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => AppSettings::default(),
            Err(err) => return Err(err),
        };
        if let Some(one) = settings.last_project.take() {
            settings.remember_project(one);
        }
        Ok(settings)
    }

    /// The remembered projects that are still on disk, freshest first.
    ///
    /// A path that vanished is not a project to reopen: the sidebar would name
    /// a folder that no longer answers, which is the interface lying about
    /// state (§0). Forgetting it is cheaper than explaining it.
    pub fn projects(&self) -> Vec<&Path> {
        self.projects
            .iter()
            .map(PathBuf::as_path)
            .filter(|path| path.is_dir())
            .collect()
    }

    /// Puts the project first, which is also how it is added.
    ///
    /// Order is «last opened», not «first added»: the list is read top down
    /// and what was worked on today belongs at the top of it.
    pub fn remember_project(&mut self, path: PathBuf) {
        self.projects.retain(|known| known != &path);
        self.projects.insert(0, path);
    }

    /// Drops the project from the list. The folder itself is not touched:
    /// forgetting a project is a window action, not a change to the disk.
    pub fn forget_project(&mut self, path: &Path) {
        self.projects.retain(|known| known != path);
        self.project_details.remove(path);
    }

    pub fn project_details(&self, path: &Path) -> crate::project_entries::ProjectDetails {
        self.project_details.get(path).cloned().unwrap_or_default()
    }

    pub fn set_project_details(
        &mut self,
        path: PathBuf,
        details: crate::project_entries::ProjectDetails,
    ) {
        self.project_details.insert(path, details);
    }

    pub fn prefs(&self) -> &Preferences {
        &self.prefs
    }

    pub fn set_prefs(&mut self, prefs: Preferences) {
        self.prefs = prefs;
    }

    pub fn last_startup(&self) -> Option<&Startup> {
        self.last_startup.as_ref()
    }

    pub fn set_last_startup(&mut self, startup: Startup) {
        self.last_startup = Some(startup);
    }

    pub fn clear_last_startup(&mut self) {
        self.last_startup = None;
    }

    fn save_locked(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(text.as_bytes())?;
        temp.flush()?;
        temp.persist(dir.join(FILE))
            .map(|_| ())
            .map_err(|e| e.error)
    }

    /// Written through a unique temporary file under a lock so concurrent
    /// saves never corrupt `settings.json` or race on one `.tmp` path.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let _guard = SETTINGS_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        self.save_locked(dir)
    }

    /// Serializes a load-modify-save cycle across threads in this process and
    /// refuses to overwrite an unreadable or malformed `settings.json`.
    pub fn update<R>(dir: &Path, f: impl FnOnce(&mut AppSettings) -> R) -> io::Result<(Self, R)> {
        let _guard = SETTINGS_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = Self::load_strict(dir)?;
        let before = settings.clone();
        let out = f(&mut settings);
        if settings != before {
            settings.save_locked(dir)?;
        }
        Ok((settings, out))
    }

    /// Serializes a fallible load-modify-save cycle, skipping writes on `Err`.
    pub fn try_update<R, E>(
        dir: &Path,
        f: impl FnOnce(&mut AppSettings) -> Result<R, E>,
    ) -> Result<(Self, R), String>
    where
        E: std::fmt::Display,
    {
        let _guard = SETTINGS_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = Self::load_strict(dir).map_err(|e| e.to_string())?;
        let before = settings.clone();
        let out = f(&mut settings).map_err(|e| e.to_string())?;
        if settings != before {
            settings.save_locked(dir).map_err(|e| e.to_string())?;
        }
        Ok((settings, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicU32, Ordering};

    /// Own temp directory rather than a crate for it, as in the core's tests.
    /// The counter is what makes the name unique: tests run in parallel and a
    /// Windows clock is coarse enough to hand two of them the same instant.
    fn temp_dir() -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("yaca-settings-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn missing_file_is_defaults() {
        let dir = temp_dir();
        assert_eq!(AppSettings::load(&dir), AppSettings::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_file_is_defaults() {
        let dir = temp_dir();
        fs::write(dir.join(FILE), "{ not json").unwrap();
        assert_eq!(AppSettings::load(&dir), AppSettings::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remembered_projects_survive_a_save_freshest_first() {
        let dir = temp_dir();
        let one = project(&dir, "one");
        let two = project(&dir, "two");

        let mut settings = AppSettings::default();
        settings.remember_project(one.clone());
        settings.remember_project(two.clone());
        settings.save(&dir).unwrap();

        let loaded = AppSettings::load(&dir);
        assert_eq!(loaded.projects(), vec![two.as_path(), one.as_path()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reopening_a_known_project_moves_it_up_without_doubling_it() {
        let dir = temp_dir();
        let one = project(&dir, "one");
        let two = project(&dir, "two");

        let mut settings = AppSettings::default();
        settings.remember_project(one.clone());
        settings.remember_project(two.clone());
        settings.remember_project(one.clone());

        assert_eq!(settings.projects(), vec![one.as_path(), two.as_path()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vanished_project_is_forgotten() {
        let dir = temp_dir();
        let mut settings = AppSettings::default();
        settings.remember_project(dir.join("gone"));
        assert!(settings.projects().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgetting_takes_out_one_and_leaves_the_rest() {
        let dir = temp_dir();
        let one = project(&dir, "one");
        let two = project(&dir, "two");

        let mut settings = AppSettings::default();
        settings.remember_project(one.clone());
        settings.remember_project(two.clone());
        settings.forget_project(&two);

        assert_eq!(settings.projects(), vec![one.as_path()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Preferences survive a save, and a file written before they existed
    /// loads as the defaults rather than as everything switched off.
    #[test]
    fn preferences_survive_a_save_and_an_older_file() {
        use crate::prefs::Theme;

        let dir = temp_dir();
        let mut settings = AppSettings::load(&dir);
        assert_eq!(settings.prefs(), &Preferences::default());

        let prefs = Preferences {
            theme: Theme::Night,
            notifications: false,
            co_author_commits: true,
            ..Preferences::default()
        };
        settings.set_prefs(prefs.clone());
        settings.save(&dir).unwrap();

        assert_eq!(AppSettings::load(&dir).prefs(), &prefs);

        // A file from before the field: the list survives, the look defaults.
        fs::write(dir.join(FILE), r#"{ "projects": [] }"#).unwrap();
        assert_eq!(AppSettings::load(&dir).prefs(), &Preferences::default());

        fs::remove_dir_all(&dir).unwrap();
    }

    /// The home screen's last choice survives a restart, and one this build
    /// cannot read is dropped without taking the project list with it.
    #[test]
    fn the_last_startup_survives_a_save_and_a_broken_one_is_dropped() {
        use yaca_core::{Effort, Mode};

        let dir = temp_dir();
        let one = project(&dir, "one");
        let startup = Startup {
            mode: Mode::Auto,
            provider: "mimo".into(),
            model: "mimo-v2.6-flash".into(),
            effort: Effort::Medium,
        };
        let mut settings = AppSettings::default();
        settings.remember_project(one.clone());
        settings.set_last_startup(startup.clone());
        settings.save(&dir).unwrap();
        assert_eq!(AppSettings::load(&dir).last_startup(), Some(&startup));

        let json = serde_json::json!({
            "projects": [one],
            "lastStartup": { "mode": "someday", "provider": "x", "model": "y", "effort": "max" },
        });
        fs::write(dir.join(FILE), json.to_string()).unwrap();
        let loaded = AppSettings::load(&dir);
        assert_eq!(loaded.last_startup(), None);
        assert_eq!(loaded.projects(), vec![one.as_path()]);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// The one project of the previous version arrives as the first of the
    /// list, and leaves the file on the next save.
    #[test]
    fn a_single_remembered_project_migrates_into_the_list() {
        let dir = temp_dir();
        let one = project(&dir, "one");
        let json = serde_json::json!({ "lastProject": one });
        fs::write(dir.join(FILE), json.to_string()).unwrap();

        let settings = AppSettings::load(&dir);
        assert_eq!(settings.projects(), vec![one.as_path()]);

        settings.save(&dir).unwrap();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains("lastProject"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn update_refuses_to_overwrite_corrupt_settings_file() {
        let dir = temp_dir();
        let raw = "{ corrupt settings";
        fs::write(dir.join(FILE), raw).unwrap();

        let err = AppSettings::update(&dir, |s| s.remember_project(dir.join("p"))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), raw);
        fs::remove_dir_all(&dir).unwrap();
    }
}
