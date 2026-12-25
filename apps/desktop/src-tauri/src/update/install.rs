//! Installing the release the check found.
//!
//! The download, the signature and the install itself belong to
//! `tauri-plugin-updater`: it knows how the manifest names the installer of each
//! system, how to start it so the application comes back, and what a wrong
//! signature looks like. This file is the shell's part — which release, when to
//! refuse, and what the window is told while it happens.
//!
//! # Which release
//!
//! The manifest is addressed by the tag the check chose (`crate::update::manifest_url`),
//! not by `releases/latest`, which is a release without prereleases. The plugin
//! then takes any version the manifest announces, so the comparator is narrowed
//! to exactly the version the check found, and only when it is newer than the
//! running build: a manifest naming an older, validly signed build is refused
//! before anything is downloaded, whatever the check said.
//!
//! # How long it may take
//!
//! The plugin's `timeout` limits a whole request, body included, so it suits
//! the manifest and not the installer: a slow but healthy line would be cut off
//! halfway. The download has no total limit; it is given up when no byte has
//! arrived for a minute (`progress::STALL`).
//!
//! # What it does to the window
//!
//! On Windows the plugin starts the installer and ends the process with
//! `std::process::exit`, which skips Tauri's exit hooks; what they would have
//! saved is saved just before ([`before_exit`]). The installer
//! (`/P /UPDATE /R`, the passive mode of `tauri.conf.json`) puts the new build in
//! place and starts it again. Everywhere else the new build is on disk once the
//! call returns, and the restart is this module's.
//!
//! A turn that is running when this starts is interrupted by the restart. The
//! core keeps what was recorded, but the work of the half-finished call is
//! gone, so that is the person's decision: [`install_app_update`] refuses while
//! a chat is busy unless asked twice. That refusal lasts only as long as its
//! reason: when the last turn ends, the offer comes back as it was.
//!
//! # A failure is about one attempt
//!
//! A stopped install stays on screen until something makes it stale: the next
//! answer of the check ([`forget_failure`]) or, for `busy`, the end of the turn.
//! Otherwise a newer release would be offered under the error of the last one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_updater::{Error, UpdaterExt};
use tauri_plugin_window_state::AppHandleExt;
use yaca_core::update::{ReleaseInfo, Version};

use super::progress::{stalled, Progress, STALL, STALL_TICK};
use crate::state::AppState;

/// The channel the install reports on. Both windows listen.
pub const UPDATE_INSTALL_CHANNEL: &str = "yaca://update-install";

/// The manifest is a few hundred bytes: anything longer is a dead line, and the
/// card would sit at "downloading 0%" with no way to call it off.
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The refusal code for a running turn; it clears itself when the turn ends.
const BUSY: &str = "busy";

/// Where the install has got. Kept in the shell and broadcast, like the answer
/// of the check: the card in the sidebar and the About screen show one fact.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateInstall {
    pub phase: InstallPhase,
    /// Bytes downloaded so far, for the bar.
    #[ts(type = "number")]
    pub received: u64,
    /// What the server said the file weighs, when it said it.
    #[ts(type = "number | null")]
    pub total: Option<u64>,
    /// Why the last attempt stopped, as a code the window puts in words
    /// (`offline`, `signature`, `no_artifact`, `install_failed`, `busy`, ...).
    pub error: Option<String>,
}

/// How far the install has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum InstallPhase {
    /// Nothing has been started in this run of the application.
    #[default]
    Idle,
    Downloading,
    /// The file is here and is being checked and put in place.
    Installing,
    /// Stopped, with `error` saying why.
    Failed,
}

/// Serializes update installations across sidebar and About triggers.
static INSTALLING: AtomicBool = AtomicBool::new(false);

struct InstallGuard;

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::SeqCst);
    }
}

/// The button. Downloads the release the last check found, verifies its
/// signature and installs it.
///
/// `force` is the second press of someone who was told that a turn is running.
#[tauri::command]
pub async fn install_app_update(app: AppHandle, force: bool) -> Result<(), String> {
    // A development build has no installed bundle to replace: the installer
    // would overwrite the release one on this machine instead. Nothing can be
    // installing in one, so this needs no guard.
    if cfg!(dev) {
        return refuse(&app, "dev_build");
    }

    // The guard comes before any refusal: a press that arrives while a download
    // runs must not publish `failed` over the progress of that download.
    if INSTALLING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }
    let _guard = InstallGuard;

    let release = match app.state::<AppState>().update().and_then(|check| check.latest) {
        Some(release) => release,
        None => return refuse(&app, "nothing"),
    };

    if !force && running_turn(&app) {
        // Published first, so the watch that takes it back finds it in place.
        let refused = refuse(&app, BUSY);
        clear_busy_when_idle(&app);
        return refused;
    }

    let progress = Arc::new(Progress::default());
    publish(&app, progress.install(InstallPhase::Downloading));

    match download_and_install(&app, &release, force, &progress).await {
        Ok(()) => {}
        Err(code) => {
            let stopped = UpdateInstall {
                error: Some(code.clone()),
                ..progress.install(InstallPhase::Failed)
            };
            publish(&app, stopped);
            if code == BUSY {
                clear_busy_when_idle(&app);
            }
            return Err(code);
        }
    }

    // Windows: the installer is already running, and the plugin ends this
    // process before it returns. Elsewhere the new build is on disk while the
    // old one is still running, and coming back is ours to do.
    restart(&app)
}

/// Coming back after the install: the installer does it on Windows, this process
/// does it everywhere else.
#[cfg(windows)]
fn restart(_app: &AppHandle) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
fn restart(app: &AppHandle) -> Result<(), String> {
    app.restart()
}

/// What the install is doing, for a window that was reloaded in the middle of
/// one — the same reason `update_status` exists.
#[tauri::command]
pub fn install_status(state: tauri::State<'_, AppState>) -> UpdateInstall {
    state.install()
}

/// A refusal is a state too: the window that shows it may be reloaded, and it
/// would otherwise come back offering an update that was just turned down for a
/// reason it no longer knows.
fn refuse(app: &AppHandle, code: &str) -> Result<(), String> {
    publish(
        app,
        UpdateInstall {
            phase: InstallPhase::Failed,
            error: Some(code.to_string()),
            ..UpdateInstall::default()
        },
    );
    Err(code.to_string())
}

/// Whether a chat is in the middle of a turn right now.
fn running_turn(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .live()
        .iter()
        .any(|(chat, _)| chat.state().busy)
}

/// Takes the `busy` refusal back once no turn is running, so the card does not
/// go on saying "a turn is running, install anyway" after it has ended.
///
/// `chats_changed` moves whenever a chat's busy flag does. The receiver is taken
/// before the first look, so a turn that ends between the look and the wait
/// still wakes it. Several of these may run after repeated presses; each only
/// clears a refusal that is still `busy`, so they cannot undo a newer state.
fn clear_busy_when_idle(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut changed = app.state::<AppState>().chats_changed();
        while running_turn(&app) {
            if changed.changed().await.is_err() {
                return;
            }
        }
        forget(&app, |install| {
            install.phase == InstallPhase::Failed && install.error.as_deref() == Some(BUSY)
        });
    });
}

/// A fresh answer of the check makes the last failure stale: it was about an
/// attempt at what may now be another release, or no release at all. A running
/// install is not a failure and is left alone.
pub(crate) fn forget_failure(app: &AppHandle) {
    forget(app, |install| install.phase == InstallPhase::Failed);
}

/// Back to idle, if the current state is still the one `stale` describes. The
/// test and the reset are one step under the state's lock, so a download that
/// starts in between is not wiped.
fn forget(app: &AppHandle, stale: impl FnOnce(&UpdateInstall) -> bool) {
    if let Some(idle) = app.state::<AppState>().reset_install_if(stale) {
        let _ = app.emit(UPDATE_INSTALL_CHANNEL, idle);
    }
}

/// Whether the manifest describes the release the check chose, and that release
/// is newer than this build. Both sides go through the core's parser, so
/// spellings of one version (`1.2` and `1.2.0`) agree; anything unreadable is
/// a no.
fn wanted(expected: Version, running: &str, remote: &str) -> bool {
    let newer = Version::parse(running).is_some_and(|running| expected > running);
    newer && Version::parse(remote) == Some(expected)
}

/// What the shell does before the plugin ends the process on Windows: what
/// `AppHandle::exit` would have run and `std::process::exit` will not.
fn before_exit(app: &AppHandle) {
    for (handle, _) in app.state::<AppState>().live() {
        handle.cancel_now();
    }
    yaca_core::computer::native_backend().release_all_inputs();
    app.state::<crate::computer_overlay::OverlayManager>()
        .shutdown();
    if let Err(why) = app.save_window_state(crate::WINDOW_STATE) {
        eprintln!("warning: could not save the window state before updating: {why}");
    }
}

async fn download_and_install(
    app: &AppHandle,
    release: &ReleaseInfo,
    force: bool,
    progress: &Arc<Progress>,
) -> Result<(), String> {
    let expected = Version::parse(&release.version).ok_or_else(|| "no_artifact".to_string())?;
    let raw_manifest =
        crate::update::manifest_url(&release.tag).map_err(|_| "no_artifact".to_string())?;
    let endpoint = Url::parse(&raw_manifest).map_err(|_| "no_artifact".to_string())?;

    let exit_app = app.clone();
    let updater = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|_| "no_artifact".to_string())?
        .timeout(MANIFEST_TIMEOUT)
        .version_comparator(move |running, remote| {
            wanted(expected, &running.to_string(), &remote.version.to_string())
        })
        .on_before_exit(move || before_exit(&exit_app))
        .build()
        .map_err(code)?;

    // `None` is the comparator saying no: this manifest does not describe the
    // release the check offered, or that release is not newer than this build.
    let Some(mut update) = updater.check().await.map_err(code)? else {
        return Err("no_artifact".into());
    };
    // The manifest's limit would cut the installer off mid-way; the stall
    // watch below takes its place.
    update.timeout = None;

    let chunks = progress.clone();
    let chunks_app = app.clone();
    let finished = progress.clone();

    let mut reported = u64::MAX;
    let download = update.download(
        move |chunk, size| {
            chunks.received.fetch_add(chunk as u64, Ordering::Relaxed);
            if let Some(size) = size {
                chunks.total.store(size, Ordering::Relaxed);
            }
            // A message per chunk would be thousands for one bar.
            let percent = chunks.percent().unwrap_or(0);
            if percent == reported {
                return;
            }
            reported = percent;
            publish(&chunks_app, chunks.install(InstallPhase::Downloading));
        },
        move || {
            finished.downloaded.store(true, Ordering::Relaxed);
        },
    );

    // Dropping the download future drops its request: a stalled line is closed,
    // not left to hang behind a card that says it failed.
    let bytes = tokio::select! {
        result = download => result.map_err(code)?,
        () = stalled(progress, STALL, STALL_TICK) => return Err("offline".into()),
    };

    if !force && running_turn(app) {
        return Err(BUSY.into());
    }

    publish(app, progress.install(InstallPhase::Installing));
    update.install(&bytes).map_err(code)
}

fn publish(app: &AppHandle, install: UpdateInstall) {
    app.state::<AppState>().set_install(install.clone());
    let _ = app.emit(UPDATE_INSTALL_CHANNEL, install);
}

/// The plugin's failure as a code. The enum is `#[non_exhaustive]`, so the last
/// arm takes whatever a newer plugin adds.
fn code(error: Error) -> String {
    match error {
        Error::Reqwest(_) | Error::Network(_) => "offline".into(),
        Error::ReleaseNotFound
        | Error::Serialization(_)
        | Error::TargetNotFound(_)
        | Error::TargetsNotFound(_)
        | Error::EmptyEndpoints => "no_artifact".into(),
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. } => "signature".into(),
        _ => "install_failed".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_without_a_manifest_is_not_a_network_failure() {
        // Releases published before the app could install itself carry no
        // `latest.json`; the card then offers the page, not a retry.
        assert_eq!(code(Error::ReleaseNotFound), "no_artifact");
        assert_eq!(
            code(Error::TargetNotFound("windows-x86_64-nsis".into())),
            "no_artifact"
        );
    }

    #[test]
    fn a_line_that_broke_is_the_network_and_a_bad_signature_is_the_file() {
        assert_eq!(code(Error::Network("timed out".into())), "offline");
        assert_eq!(
            code(Error::SignedVersionMismatch {
                signed: "1.0.0".into(),
                announced: "1.0.1".into(),
            }),
            "signature"
        );
        assert_eq!(code(Error::InvalidUpdaterFormat), "install_failed");
    }

    #[test]
    fn only_the_offered_release_and_only_upward() {
        let offered = Version::parse("1.9.0-beta").unwrap();
        assert!(wanted(offered, "1.0.9", "1.9.0-beta"));
        assert!(wanted(offered, "1.0.9", "1.9.0-beta.0"), "one version, two spellings");
        assert!(!wanted(offered, "1.0.9", "1.0.8"), "the manifest names another build");

        // The downgrade a stale or wrong answer of the check would carry out.
        let older = Version::parse("1.0.9").unwrap();
        assert!(!wanted(older, "1.9.0-beta", "1.0.9"));
        assert!(!wanted(older, "1.0.9", "1.0.9"), "not a reinstall either");
        assert!(!wanted(offered, "soon", "1.9.0-beta"));
    }

    #[test]
    fn an_idle_install_has_nothing_to_draw() {
        let idle = UpdateInstall::default();
        assert_eq!(idle.phase, InstallPhase::Idle);
        assert_eq!(idle.received, 0);
        assert_eq!(idle.total, None);
        assert_eq!(idle.error, None);
    }
}
