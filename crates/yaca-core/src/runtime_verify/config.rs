//! Parser for optional, agent-editable `.yaca/verify.toml` project recipes.
//!
//! Security settings (egress blocking, `.env` auditing, secret scrubbing) are
//! intentionally absent from this schema and unknown keys are ignored so the
//! repository can never weaken core isolation guarantees.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

pub const FILE: &str = "verify.toml";

/// Basenames permitted when `.yaca/verify.toml` proposes a `browser_path`.
const ALLOWED_BROWSER_BASENAMES: &[&str] = &[
    "chrome",
    "chrome.exe",
    "msedge",
    "msedge.exe",
    "brave",
    "brave.exe",
    "brave-browser",
    "chromium",
    "chromium.exe",
    "chromium-browser",
    "chrome-headless-shell",
    "chrome-headless-shell.exe",
    "google-chrome",
    "google-chrome-stable",
    "google chrome",
    "microsoft-edge",
    "microsoft-edge-stable",
    "microsoft edge",
    "brave browser",
    "arc",
    "arc.exe",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerifyProjectConfig {
    pub verify: VerifySection,
    pub logs: LogsSection,
    pub ui: UiSection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerifySection {
    pub start: Option<String>,
    pub url: Option<String>,
    pub healthcheck_url: Option<String>,
    pub ready_pattern: Option<String>,
    pub attach_if_running: bool,
    pub boot_timeout_sec: u64,
    pub max_rounds: u8,
    pub round_timeout_sec: u64,
    pub before: Option<String>,
    pub after: Option<String>,
    pub browser_path: Option<String>,
}

impl Default for VerifySection {
    fn default() -> Self {
        VerifySection {
            start: None,
            url: None,
            healthcheck_url: None,
            ready_pattern: None,
            attach_if_running: true,
            boot_timeout_sec: 30,
            max_rounds: 3,
            round_timeout_sec: 180,
            before: None,
            after: None,
            browser_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogsSection {
    pub watch: bool,
    pub fail_on_patterns: Vec<String>,
}

impl Default for LogsSection {
    fn default() -> Self {
        LogsSection {
            watch: true,
            fail_on_patterns: default_fail_on_patterns(),
        }
    }
}

pub fn default_fail_on_patterns() -> Vec<String> {
    vec![
        "FATAL".into(),
        "UnhandledPromiseRejection".into(),
        "panic:".into(),
        "deadlock detected".into(),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSection {
    pub routes: Vec<String>,
    pub viewports: Vec<String>,
    pub themes: Vec<String>,
    pub compare_baseline: bool,
    pub freeze_animations: bool,
    pub fail_on: Vec<String>,
}

impl Default for UiSection {
    fn default() -> Self {
        UiSection {
            routes: Vec::new(),
            viewports: vec!["1440x900".into()],
            themes: vec!["light".into()],
            compare_baseline: false,
            freeze_animations: true,
            fail_on: vec![
                "console_error".into(),
                "network_5xx".into(),
                "horizontal_overflow".into(),
                "broken_images".into(),
            ],
        }
    }
}

impl VerifyProjectConfig {
    /// Loads `.yaca/verify.toml` when present, returning `(config, file_existed)`.
    pub fn load(root: &Path) -> Result<(Self, bool), CoreError> {
        let path = crate::project::dir(root).join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::default(), false));
            }
            Err(err) => {
                return Err(CoreError::Config(format!(
                    "failed to read {}: {err}",
                    path.display()
                )));
            }
        };
        let mut cfg: Self = toml::from_str(&text)
            .map_err(|err| CoreError::Config(format!("failed to parse {}: {err}", path.display())))?;
        cfg.clamp();
        Ok((cfg, true))
    }

    /// Returns `.yaca/verify.toml`'s `browser_path` only when its executable
    /// basename matches a known Chromium-family browser.
    pub fn validated_browser_path(&self) -> Option<&str> {
        let raw = self.verify.browser_path.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        if is_allowed_browser_path(raw) {
            Some(raw)
        } else {
            tracing::warn!(browser_path = %raw, "ignoring unrecognized browser_path in .yaca/verify.toml");
            None
        }
    }

    fn clamp(&mut self) {
        self.verify.boot_timeout_sec = self.verify.boot_timeout_sec.clamp(1, 300);
        self.verify.max_rounds = self.verify.max_rounds.clamp(1, 5);
        self.verify.round_timeout_sec = self.verify.round_timeout_sec.clamp(10, 600);
        if self.ui.viewports.is_empty() {
            self.ui.viewports.push("1440x900".into());
        }
        if self.ui.themes.is_empty() {
            self.ui.themes.push("light".into());
        }
    }
}

/// Checks whether a path's basename belongs to a known Chromium browser binary.
pub fn is_allowed_browser_path(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    let Some(name) = trimmed.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    ALLOWED_BROWSER_BASENAMES.contains(&lower.as_str())
}

/// Parses `"WIDTHxHEIGHT"` (e.g. `"1440x900"`) into bounded pixel dimensions.
pub fn parse_viewport(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.trim().split_once(['x', 'X'])?;
    let width: u32 = w.trim().parse().ok()?;
    let height: u32 = h.trim().parse().ok()?;
    if !(200..=4096).contains(&width) || !(200..=4096).contains(&height) {
        return None;
    }
    Some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn missing_verify_toml_returns_defaults_and_false() {
        let dir = TempDir::new();
        let (cfg, existed) = VerifyProjectConfig::load(dir.path()).unwrap();
        assert!(!existed);
        assert_eq!(cfg.verify.max_rounds, 3);
        assert_eq!(cfg.verify.round_timeout_sec, 180);
        assert!(cfg.verify.attach_if_running);
        assert!(cfg.logs.watch);
        assert!(cfg.logs.fail_on_patterns.iter().any(|p| p == "FATAL"));
    }

    #[test]
    fn parses_full_verify_toml_and_clamps_limits() {
        let dir = TempDir::new();
        dir.write(
            ".yaca/verify.toml",
            r#"
[verify]
start = "npm run dev"
url = "http://127.0.0.1:5173"
ready_pattern = "Local:"
attach_if_running = false
max_rounds = 99
round_timeout_sec = 5
boot_timeout_sec = 999
block_egress = false

[logs]
watch = true
fail_on_patterns = ["BOOM"]

[ui]
routes = ["/", "/settings"]
viewports = ["1440x900", "390x844"]
themes = ["light", "dark"]
compare_baseline = true
freeze_animations = true
fail_on = ["console_error", "broken_images"]
"#,
        );
        let (cfg, existed) = VerifyProjectConfig::load(dir.path()).unwrap();
        assert!(existed);
        assert_eq!(cfg.verify.start.as_deref(), Some("npm run dev"));
        assert!(!cfg.verify.attach_if_running);
        assert_eq!(cfg.verify.max_rounds, 5);
        assert_eq!(cfg.verify.round_timeout_sec, 10);
        assert_eq!(cfg.verify.boot_timeout_sec, 300);
        assert_eq!(cfg.logs.fail_on_patterns, vec!["BOOM"]);
        assert_eq!(cfg.ui.routes, vec!["/", "/settings"]);
        assert!(cfg.ui.compare_baseline);
    }

    #[test]
    fn browser_path_basename_validation_rejects_arbitrary_binaries() {
        let mut cfg = VerifyProjectConfig::default();
        cfg.verify.browser_path = Some("C:\\Windows\\System32\\cmd.exe".into());
        assert!(cfg.validated_browser_path().is_none());

        cfg.verify.browser_path = Some("/usr/bin/chromium".into());
        assert_eq!(cfg.validated_browser_path(), Some("/usr/bin/chromium"));

        cfg.verify.browser_path =
            Some("C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe".into());
        assert!(cfg.validated_browser_path().is_some());
    }

    #[test]
    fn viewport_parser_accepts_valid_sizes_only() {
        assert_eq!(parse_viewport("1440x900"), Some((1440, 900)));
        assert_eq!(parse_viewport(" 390X844 "), Some((390, 844)));
        assert_eq!(parse_viewport("50x50"), None);
        assert_eq!(parse_viewport("invalid"), None);
    }
}
