//! Update check: by hand from the About screen and on its own in the
//! background.
//!
//! The question and the choice of the answer are in `yaca_core::update`; this
//! is the shell part: when to ask, where the answer is kept and who is told.
//!
//! The answer is kept here and broadcast, as preferences are, because the About
//! screen lives in the settings window and the notice bar in the main one.
//! They must show the same thing (§0), and neither can ask the other.
//!
//! A newer release is offered, not forced: the card in the sidebar says which one
//! and what it changes, and installing it is one press. What that press does is
//! in [`install`].

pub(crate) mod install;
mod progress;

pub use install::UpdateInstall;

use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use yaca_core::update::{self, UpdateCheck};

use crate::state::AppState;

/// The channel a fresh answer arrives on. Both windows listen.
pub const UPDATE_CHANNEL: &str = "yaca://update";

/// The version of this build: the workspace version, the one the installer and
/// the About screen show.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Wait after start before the first background check: the window is busy
/// opening chats, and a request to GitHub is not worth competing for it.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);

/// Gap between background checks. GitHub allows sixty anonymous requests an
/// hour per address; one every six hours leaves the rest to everything else
/// behind the same address.
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// First wait after a failed background check. A machine that woke up before
/// its network did would otherwise hear about the release six hours late.
/// Doubles on each failure in a row, up to [`EVERY`], so a lasting outage or an
/// exhausted quota is not hammered.
const RETRY_FIRST: Duration = Duration::from_secs(5 * 60);

/// The wait after another failure in a row.
fn next_retry(after: Duration) -> Duration {
    (after * 2).min(EVERY)
}

/// Asks GitHub, keeps the answer, tells every window. A fresh answer also
/// clears the failure of the last install attempt: it was about the release
/// offered then.
async fn ask(app: &AppHandle) -> Result<UpdateCheck, String> {
    let check = update::check(CURRENT).await.map_err(|e| e.to_string())?;
    app.state::<AppState>().set_update(check.clone());
    let _ = app.emit(UPDATE_CHANNEL, check.clone());
    install::forget_failure(app);
    Ok(check)
}

/// Rejects tags containing path/query characters, `+` metadata, empty segments,
/// or non-semver shapes before interpolating them into release download URLs.
pub fn valid_release_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 64 || !tag.is_ascii() {
        return false;
    }
    let body = tag.strip_prefix('v').unwrap_or(tag);
    let (core, pre) = match body.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (body, None),
    };
    let mut nums = core.split('.');
    let valid_core = matches!(
        (nums.next(), nums.next(), nums.next(), nums.next()),
        (Some(a), Some(b), Some(c), None)
            if !a.is_empty()
                && !b.is_empty()
                && !c.is_empty()
                && a.bytes().all(|x| x.is_ascii_digit())
                && b.bytes().all(|x| x.is_ascii_digit())
                && c.bytes().all(|x| x.is_ascii_digit())
    );
    if !valid_core {
        return false;
    }
    match pre {
        None => true,
        Some(p) => {
            !p.is_empty()
                && p.split('.').all(|seg| {
                    !seg.is_empty()
                        && seg
                            .bytes()
                            .all(|x| x.is_ascii_alphanumeric() || x == b'-')
                })
        }
    }
}

/// Where the updater manifest of a release lies.
///
/// `tauri-action` puts one into every release it builds, with the installer of
/// each system listed under its own target name. It is addressed by tag, not by
/// `releases/latest`: that page is the newest release, and a beta build is
/// offered the next beta (`yaca_core::update`).
pub fn manifest_url(tag: &str) -> Result<String, String> {
    if !valid_release_tag(tag) {
        return Err(format!("invalid release tag: {tag}"));
    }
    Ok(format!(
        "https://github.com/{}/releases/download/{tag}/latest.json",
        update::REPOSITORY
    ))
}

/// The button. Always asks, whatever the automatic-check setting says; the
/// error is a code for the window to put in words (`UpdateError`).
#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<UpdateCheck, String> {
    ask(&app).await
}

/// What the last check found, or `None` before the first one finished.
#[tauri::command]
pub fn update_status(state: tauri::State<'_, AppState>) -> Option<UpdateCheck> {
    state.update()
}

/// The background check. The setting is read on every round, so turning it
/// off takes effect without a restart, and turning it on does not wait for one.
/// A failed round is silent: nobody asked. It is tried again sooner than a
/// round that succeeded ([`RETRY_FIRST`]).
pub fn watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_AFTER).await;
        let mut retry = RETRY_FIRST;
        loop {
            if app.state::<AppState>().prefs().check_updates {
                match ask(&app).await {
                    Ok(_) => {
                        retry = RETRY_FIRST;
                        tokio::time::sleep(EVERY).await;
                    }
                    Err(_) => {
                        tokio::time::sleep(retry).await;
                        retry = next_retry(retry);
                    }
                }
            } else {
                // Off: look again soon, so switching it on is noticed.
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_check_backs_off_up_to_the_regular_gap() {
        let mut wait = RETRY_FIRST;
        let mut waits = vec![wait];
        for _ in 0..8 {
            wait = next_retry(wait);
            waits.push(wait);
        }
        assert_eq!(waits[1], Duration::from_secs(10 * 60));
        assert!(waits.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(*waits.last().unwrap(), EVERY, "never longer than a regular round");
    }

    #[test]
    fn the_manifest_of_a_release_lies_under_its_tag() {
        assert_eq!(
            manifest_url("v1.0.1-beta").unwrap(),
            "https://github.com/Zorahm/yaca/releases/download/v1.0.1-beta/latest.json"
        );
        for bad in [
            "",
            "v1.0",
            "v1.0.0+build1",
            "v1.0.0/../other",
            "v1.0.0/extra",
            "v1.0.0\\extra",
            "v1.0.0?foo=bar",
            "v1.0.0..beta",
            "v1.0.0-beta..1",
        ] {
            assert!(manifest_url(bad).is_err(), "accepted invalid tag {bad}");
        }
    }
}
