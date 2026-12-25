//! What the human chose about the application itself (§10).
//!
//! Application level, not project level, and for the same reason the provider
//! list is: a project does not get to decide what the window looks like or
//! whether it may raise a toast. It rides in the shell's own `settings.json`
//! next to the remembered projects — see [`crate::settings`].
//!
//! Nothing here reaches the core. Theme, gutter and line height are
//! three attributes on `<html>` and nothing more (`src/ui/tokens.css`); the
//! language picks a dictionary; notifications are read by [`crate::notify`],
//! which is shell code too. The core stays headless.
//!
//! Every field has a default, so a file written by an older build means
//! "the defaults" rather than "everything off". The theme's default is Paper:
//! the window is drawn as a proof on paper (§2), and Night is the edition one
//! asks for.
//!
//! There is no accent to choose. The window has no accent role: the main
//! button is ink and red marks only what needs the human's eye, so a picker
//! would have had nothing to recolour. An `accent` key left in a file by an
//! earlier build is ignored on load and gone on the next save.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use yaca_core::{ComputerUseMode, CuaDriverConfig, ShellChoice};

/// Which of the two themes, or the one the OS asks for (§2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    Night,
    /// The default (§2).
    #[default]
    Paper,
    System,
}

/// Interface language (§14), or the one the OS asks for.
///
/// Spelled the way the dictionaries are keyed, so the window can hand the
/// value straight to `src/i18n` instead of translating between two spellings
/// of the same choices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Ru,
    En,
    /// Simplified Chinese.
    Zh,
    Es,
    Ja,
    Ko,
    De,
    Fr,
    /// Brazilian Portuguese.
    Pt,
    /// Ask the webview, which is what happened before this setting existed.
    #[default]
    System,
}

/// Brightness of the animated edge glow around the window the agent controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum GlowBrightness {
    #[default]
    Soft,
    Medium,
    Bright,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl GlowBrightness {
    pub fn next(self) -> Self {
        match self {
            GlowBrightness::Soft => GlowBrightness::Medium,
            GlowBrightness::Medium => GlowBrightness::Bright,
            GlowBrightness::Bright => GlowBrightness::Soft,
        }
    }

    pub fn strength(self) -> f32 {
        match self {
            GlowBrightness::Soft => 0.55,
            GlowBrightness::Medium => 0.78,
            GlowBrightness::Bright => 1.0,
        }
    }
}

/// Colour palette of the edge glow around the active window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum GlowStyle {
    /// Cool blue-to-violet aurora glow.
    #[default]
    Aurora,
    /// Yaca's signature graphite-and-teal glow.
    Teal,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl GlowStyle {
    pub fn toggle(self) -> Self {
        match self {
            GlowStyle::Aurora => GlowStyle::Teal,
            GlowStyle::Teal => GlowStyle::Aurora,
        }
    }
}

/// Resting anchor of the floating Computer Use status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayBarDock {
    TopLeft,
    #[default]
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// Positioned manually by dragging away from the six dock anchors.
    Free,
}

impl OverlayBarDock {
    pub const DOCKS: [OverlayBarDock; 6] = [
        OverlayBarDock::TopLeft,
        OverlayBarDock::TopCenter,
        OverlayBarDock::TopRight,
        OverlayBarDock::BottomLeft,
        OverlayBarDock::BottomCenter,
        OverlayBarDock::BottomRight,
    ];
}

/// The whole of what §10's "Appearance" and "Notifications and language" hold.
///
/// One flat struct rather than one per section: the sections are a way of
/// laying out a window, and the file should not have to be rearranged when
/// the window is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub theme: Theme,
    /// Native webview zoom in percent (100 = no zoom). A whole percent rather
    /// than a float so the struct keeps `Eq`; read through [`Preferences::ui_zoom_scale`],
    /// which clamps whatever a hand-edited file holds.
    pub ui_zoom_percent: u16,
    /// The diff's gutter: 52 px with numbers, 14 without (§2, §6.3).
    pub line_numbers: bool,
    /// Diff line height 20 px instead of 22 (§0, §6.3).
    pub compact: bool,
    pub language: Language,
    /// An OS toast when the agent asks for permission and the window is not
    /// focused (§15). On by default: the question blocks its own tool call
    /// and waits without a timeout, so a human looking elsewhere has to be
    /// told.
    pub notifications: bool,
    /// Honour `Disallow` in a site's `robots.txt` when fetching a page (§10).
    ///
    /// On by default, and off is a real choice rather than a loophole: a
    /// staging site of one's own is often closed with `Disallow: /` merely to
    /// keep it out of search results, and refusing to read one's own page
    /// would be the tool being pious rather than useful.
    ///
    /// Read by the core, not by the shell: it rides in on
    /// `SessionConfig::respect_robots`, the same road as the mode and the
    /// effort. The core stays headless — it is handed a flag, not a settings
    /// file it has no business reading.
    pub respect_robots: bool,
    pub summarize_web_fetch: bool,
    /// Enable keyless local web search (`WebSearch`) in new chats.
    pub web_search: bool,
    /// Ask the model to credit Yaca in commits. Fixed when a chat opens so its
    /// cached system prompt stays stable; older settings keep this opt-in off.
    pub co_author_commits: bool,
    /// Which shell the agent's commands run through (§10). Windows only:
    /// elsewhere there is one shell and nothing to choose.
    ///
    /// Read by the core on the same road as the flag above
    /// (`SessionConfig::shell`), and settled for a session when it opens: the
    /// system prompt names the shell, so a chat that is already open keeps
    /// the one it started with.
    pub shell: ShellChoice,
    /// Look for a newer release on GitHub on its own: shortly after start and
    /// every few hours after (see [`crate::update`]). Off still leaves the
    /// button in the About screen; it only stops the app from asking by itself.
    pub check_updates: bool,
    /// Automatically compact conversation history when the context window nears
    /// full. Manual compaction remains available when turned off.
    pub auto_compact: bool,
    /// Run shell commands inside an OS sandbox (Windows AppContainer + Job
    /// Objects, `bwrap` on Linux, `sandbox-exec` on macOS).
    pub sandbox: bool,
    /// Network isolation mode for sandboxed commands (`offline` zero-UAC
    /// default or `allowlist-proxy`).
    pub sandbox_network: yaca_core::NetworkMode,
    /// Enable OS-level Computer Use tools (screenshots, accessibility tree,
    /// mouse/keyboard emulation, and window management) in new chats.
    /// Every action still requires explicit human permission, and pressing
    /// physical Esc halts input immediately.
    pub computer_use: bool,
    /// Active Computer Use backend: built-in native driver (`Native`) or
    /// external `cua-driver` MCP server (`CuaDriver`).
    pub computer_use_mode: ComputerUseMode,
    /// Configuration for the `cua-driver` MCP server when
    /// `computer_use_mode` is `CuaDriver`.
    pub cua_driver: CuaDriverConfig,
    /// Show the animated edge glow around the window the agent is controlling.
    pub computer_use_glow: bool,
    /// Brightness preset for the Computer Use edge glow.
    pub computer_use_glow_brightness: GlowBrightness,
    /// Colour palette for the Computer Use edge glow.
    pub computer_use_glow_style: GlowStyle,
    /// Show the floating status & stop bar while Computer Use is active.
    pub computer_use_bar: bool,
    /// Dock position of the floating Computer Use status bar.
    pub computer_use_bar_dock: OverlayBarDock,
    /// Saved horizontal position (0..=1000 permille of free work-area width)
    /// when `computer_use_bar_dock` is `Free`.
    pub computer_use_bar_x: Option<u16>,
    /// Saved vertical position (0..=1000 permille of free work-area height)
    /// when `computer_use_bar_dock` is `Free`.
    pub computer_use_bar_y: Option<u16>,
    /// Draw a brief expanding ring where Computer Use clicks.
    pub computer_use_click_ripple: bool,
    /// Allow the glow and floating bar to appear in screen recordings
    /// (when off, Windows excludes them from capture via `WDA_EXCLUDEFROMCAPTURE`).
    pub computer_use_show_in_recordings: bool,
    /// Allow adding, removing, and switching task statuses directly in the
    /// feed's todo list. Off by default for a clean read-only checklist.
    pub editable_todos: bool,
    /// Bypass ordinary permission prompts across open and new chats.
    /// Invariants (secrets, project config, workspace bounds) and standing
    /// refusals still apply.
    pub bypass_permissions: bool,
}

pub const UI_ZOOM_DEFAULT_PERCENT: u16 = 100;
const UI_ZOOM_MIN_PERCENT: u16 = 70;
const UI_ZOOM_MAX_PERCENT: u16 = 200;

impl Preferences {
    /// The webview zoom factor, clamped to the range the UI supports.
    pub fn ui_zoom_scale(&self) -> f64 {
        f64::from(self.ui_zoom_percent.clamp(UI_ZOOM_MIN_PERCENT, UI_ZOOM_MAX_PERCENT)) / 100.0
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            theme: Theme::default(),
            ui_zoom_percent: UI_ZOOM_DEFAULT_PERCENT,
            line_numbers: true,
            compact: false,
            language: Language::default(),
            notifications: true,
            respect_robots: true,
            summarize_web_fetch: false,
            web_search: true,
            co_author_commits: false,
            shell: ShellChoice::default(),
            check_updates: true,
            auto_compact: true,
            sandbox: false,
            sandbox_network: yaca_core::NetworkMode::Offline,
            computer_use: true,
            computer_use_mode: ComputerUseMode::default(),
            cua_driver: CuaDriverConfig::default(),
            computer_use_glow: true,
            computer_use_glow_brightness: GlowBrightness::default(),
            computer_use_glow_style: GlowStyle::default(),
            computer_use_bar: true,
            computer_use_bar_dock: OverlayBarDock::default(),
            computer_use_bar_x: None,
            computer_use_bar_y: None,
            computer_use_click_ripple: true,
            computer_use_show_in_recordings: false,
            editable_todos: false,
            bypass_permissions: false,
        }
    }
}

/// The channel preferences arrive on. One name for both windows: whoever
/// changed them, everyone who draws them has to hear.
pub const PREFS_CHANNEL: &str = "yaca://preferences";

/// Preferences as they are now.
///
/// Read from the shell's own state rather than the file: the file is written
/// through [`set_preferences`], which refreshes that state in the same call,
/// and a second reader of the disk would be a second answer to the same
/// question.
#[tauri::command]
pub fn preferences(state: tauri::State<'_, crate::state::AppState>) -> Preferences {
    state.prefs()
}

/// Writes preferences and tells every window at once.
///
/// The broadcast is the point of the command, not a courtesy: §10 is a
/// separate window, and a theme that changed only where it was chosen would be
/// an interface lying about state (§0). `emit` reaches every webview,
/// the settings window included, so both redraw from the same value.
///
/// The state is updated before the write. A failed write is reported, and what
/// the human sees is what they picked — a window that snapped back to the old
/// theme while the error message said "could not write" would be telling two
/// stories at once.
pub fn apply_preferences(app: &tauri::AppHandle, prefs: Preferences) -> Result<(), String> {
    use tauri::{Emitter, Manager};

    let state = app.state::<crate::state::AppState>();
    let prev_bypass = state.prefs().bypass_permissions;
    state.set_prefs(prefs.clone());
    app.state::<crate::computer_overlay::OverlayManager>()
        .apply_prefs(&prefs);
    let _ = app.emit(PREFS_CHANNEL, prefs.clone());

    if prev_bypass != prefs.bypass_permissions {
        let on = prefs.bypass_permissions;
        let handles: Vec<_> = state
            .live()
            .into_iter()
            .map(|(handle, _)| handle)
            .collect();
        if !handles.is_empty() {
            tauri::async_runtime::spawn(async move {
                for handle in handles {
                    let _ = handle.send(yaca_core::Command::SetBypass { on }).await;
                }
            });
        }
    }

    let dir = crate::config_dir()?;
    crate::settings::AppSettings::update(&dir, |settings| {
        settings.set_prefs(prefs);
    })
    .map(|_| ())
    .map_err(|e| format!("could not write settings: {e}"))
}

#[tauri::command]
pub fn set_preferences(
    app: tauri::AppHandle,
    _state: tauri::State<'_, crate::state::AppState>,
    prefs: Preferences,
) -> Result<(), String> {
    apply_preferences(&app, prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_paper_and_everything_on() {
        let prefs = Preferences::default();
        assert_eq!(prefs.theme, Theme::Paper);
        assert!(prefs.line_numbers);
        assert!(!prefs.compact);
        assert!(prefs.notifications);
        assert!(prefs.respect_robots);
        assert!(prefs.web_search);
        assert!(!prefs.co_author_commits);
        assert_eq!(prefs.shell, ShellChoice::Auto);
        assert!(prefs.check_updates);
        assert!(prefs.computer_use);
        assert_eq!(prefs.computer_use_mode, ComputerUseMode::Native);
        assert_eq!(prefs.cua_driver, CuaDriverConfig::default());
        assert!(prefs.computer_use_glow);
        assert_eq!(prefs.computer_use_glow_brightness, GlowBrightness::Soft);
        assert_eq!(prefs.computer_use_glow_style, GlowStyle::Aurora);
        assert!(prefs.computer_use_bar);
        assert_eq!(prefs.computer_use_bar_dock, OverlayBarDock::TopCenter);
        assert!(prefs.computer_use_click_ripple);
        assert!(!prefs.computer_use_show_in_recordings);
        assert!(!prefs.editable_todos);
        assert!(!prefs.bypass_permissions);
    }

    #[test]
    fn zoom_defaults_to_one_and_is_clamped() {
        let old: Preferences = serde_json::from_str(r#"{ "theme": "night" }"#).unwrap();
        assert_eq!(old.ui_zoom_scale(), 1.0);
        let wild: Preferences = serde_json::from_str(r#"{ "uiZoomPercent": 900 }"#).unwrap();
        assert_eq!(wild.ui_zoom_scale(), 2.0);
        let tiny: Preferences = serde_json::from_str(r#"{ "uiZoomPercent": 5 }"#).unwrap();
        assert_eq!(tiny.ui_zoom_scale(), 0.7);
    }

    /// A file from a build that knew fewer fields keeps the rest as they were.
    #[test]
    fn a_partial_file_fills_the_rest_with_the_defaults() {
        let prefs: Preferences = serde_json::from_str(r#"{ "theme": "night" }"#).unwrap();
        assert_eq!(prefs.theme, Theme::Night);
        assert!(prefs.line_numbers, "an unnamed field is not an off field");
        assert!(prefs.notifications);
        assert!(prefs.respect_robots);
        assert!(prefs.web_search);
        assert!(!prefs.co_author_commits);
        assert_eq!(prefs.computer_use_mode, ComputerUseMode::Native);
        assert!(prefs.cua_driver.overlay);
        assert!(!prefs.cua_driver.extra_tools);
        assert!(prefs.cua_driver.binary_path.is_none());
    }

    #[test]
    fn cua_driver_settings_survive_a_round_trip() {
        let prefs = Preferences {
            computer_use_mode: ComputerUseMode::CuaDriver,
            cua_driver: CuaDriverConfig {
                binary_path: Some("/usr/local/bin/cua-driver".into()),
                overlay: false,
                extra_tools: true,
            },
            ..Preferences::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains(r#""computerUseMode":"cuaDriver""#));
        assert!(json.contains(r#""cuaDriver":{"#));
        assert_eq!(serde_json::from_str::<Preferences>(&json).unwrap(), prefs);
    }

    #[test]
    fn commit_attribution_survives_a_settings_round_trip() {
        let prefs = Preferences {
            co_author_commits: true,
            ..Preferences::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains(r#""coAuthorCommits":true"#));
        assert_eq!(serde_json::from_str::<Preferences>(&json).unwrap(), prefs);
    }

    /// A file from the build that had an accent picker still loads: the key
    /// is dropped, the rest stands.
    #[test]
    fn an_accent_left_by_an_earlier_build_is_ignored() {
        let prefs: Preferences =
            serde_json::from_str(r#"{ "theme": "night", "accent": "teal" }"#).unwrap();
        assert_eq!(prefs.theme, Theme::Night);
        assert!(prefs.line_numbers);
    }

    /// The language is spelled the way `src/i18n` keys its dictionaries.
    #[test]
    fn the_language_is_spelled_like_the_dictionaries() {
        let json = serde_json::to_string(&Language::Ru).unwrap();
        assert_eq!(json, r#""ru""#);
        assert_eq!(
            serde_json::from_str::<Language>(r#""en""#).unwrap(),
            Language::En
        );
    }
}
