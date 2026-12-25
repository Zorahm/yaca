//! `yaca check-update`: the same question the desktop app asks GitHub, printed.
//!
//! Installing stays the desktop shell's: it needs the signed bundle and the
//! updater plugin. What the core decides — which release is newer and may be
//! offered to this build — is exercised here.

use anyhow::{anyhow, Result};
use yaca_core::update;

/// The version of this build; the workspace version, shared with the app.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

pub async fn run() -> Result<()> {
    let check = update::check(CURRENT)
        .await
        .map_err(|code| anyhow!("could not check for updates: {code}"))?;
    match check.latest {
        None => println!("Yaca {} is the newest release for its channel.", check.current),
        Some(release) => {
            let kind = if release.prerelease { " (prerelease)" } else { "" };
            println!("Yaca {} is available{kind}; this is {}.", release.version, check.current);
            println!("  {}", release.url);
            if let Some(download) = &release.download_url {
                println!("  {download}");
            }
            if !release.changelog.is_empty() {
                println!();
                println!("{}", release.changelog);
            }
        }
    }
    Ok(())
}
