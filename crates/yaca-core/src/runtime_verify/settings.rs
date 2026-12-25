//! User-level Yaca Verify security settings stored in `<config_dir>/verify.json`.
//!
//! Kept strictly outside project repositories so neither the agent nor
//! `.yaca/verify.toml` can weaken egress blocking, `.env` auditing, or secret
//! scrubbing.

use std::path::Path;

use crate::error::CoreError;

use super::types::VerifyUserSettings;

pub const FILE: &str = "verify.json";

/// Loads user-level Verify settings, returning defaults when the file is absent.
pub fn load(config_dir: &Path) -> Result<VerifyUserSettings, CoreError> {
    let path = config_dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(VerifyUserSettings::default());
        }
        Err(err) => {
            return Err(CoreError::Config(format!(
                "failed to read {}: {err}",
                path.display()
            )));
        }
    };
    let mut settings: VerifyUserSettings = serde_json::from_str(&text)
        .map_err(|err| CoreError::Config(format!("failed to parse {}: {err}", path.display())))?;
    normalize(&mut settings);
    Ok(settings)
}

/// Saves user-level Verify settings to `<config_dir>/verify.json`.
pub fn save(config_dir: &Path, settings: &VerifyUserSettings) -> Result<(), CoreError> {
    std::fs::create_dir_all(config_dir).map_err(|err| {
        CoreError::Config(format!(
            "failed to create {}: {err}",
            config_dir.display()
        ))
    })?;
    let mut clean = settings.clone();
    normalize(&mut clean);
    let text = serde_json::to_string_pretty(&clean)
        .map_err(|err| CoreError::Config(format!("failed to serialize {FILE}: {err}")))?;
    let path = config_dir.join(FILE);
    std::fs::write(&path, text)
        .map_err(|err| CoreError::Config(format!("failed to write {}: {err}", path.display())))
}

fn normalize(settings: &mut VerifyUserSettings) {
    settings.egress_allowlist = settings
        .egress_allowlist
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    settings.browser_path = settings
        .browser_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_verify::types::VerifyEnvPolicy;
    use crate::testutil::TempDir;

    #[test]
    fn missing_file_returns_secure_defaults() {
        let dir = TempDir::new();
        let settings = load(dir.path()).unwrap();
        assert_eq!(settings.env_policy, VerifyEnvPolicy::BlockAndShadow);
        assert!(settings.block_egress);
        assert!(settings.egress_allowlist.is_empty());
        assert!(!settings.strict_mode);
        assert!(settings.browser_path.is_none());
    }

    #[test]
    fn save_and_load_round_trip_and_normalize_hosts() {
        let dir = TempDir::new();
        let settings = VerifyUserSettings {
            env_policy: VerifyEnvPolicy::StrictWorktree,
            block_egress: true,
            egress_allowlist: vec![" Fonts.GoogleApis.COM ".into(), "".into()],
            browser_path: Some("  /usr/bin/chromium  ".into()),
            strict_mode: true,
        };
        save(dir.path(), &settings).unwrap();
        let loaded = load(dir.path()).unwrap();
        assert_eq!(loaded.env_policy, VerifyEnvPolicy::StrictWorktree);
        assert_eq!(loaded.egress_allowlist, vec!["fonts.googleapis.com"]);
        assert_eq!(loaded.browser_path.as_deref(), Some("/usr/bin/chromium"));
        assert!(loaded.strict_mode);
    }
}
