//! How far a download has got, and when it has stopped getting anywhere.
//!
//! Split from [`super::install`]: that file decides which release and when to
//! refuse; this one only counts bytes and watches the counter.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::install::{InstallPhase, UpdateInstall};

/// How long the download may go without a single byte before it is given up.
/// Not a limit on the whole: tens of megabytes over a slow line take minutes,
/// and that is not a failure.
pub(super) const STALL: Duration = Duration::from_secs(60);

/// How often the stall watch looks at the counter.
pub(super) const STALL_TICK: Duration = Duration::from_secs(5);

/// Where the download has got, shared with the two callbacks the plugin calls:
/// one borrows the file's progress, the other reports the end of it.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) received: AtomicU64,
    /// 0 while the server has not said how much the file weighs.
    pub(super) total: AtomicU64,
    /// The whole file is here; the install has begun.
    pub(super) downloaded: AtomicBool,
}

impl Progress {
    pub(super) fn install(&self, phase: InstallPhase) -> UpdateInstall {
        let total = self.total.load(Ordering::Relaxed);
        UpdateInstall {
            phase,
            received: self.received.load(Ordering::Relaxed),
            total: (total > 0).then_some(total),
            error: None,
        }
    }

    /// Whole percents, or nothing while the size is unknown.
    pub(super) fn percent(&self) -> Option<u64> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| self.received.load(Ordering::Relaxed) * 100 / total)
    }
}

/// Resolves when `limit` has passed with no new byte, and never once the file
/// is all here: what follows is the install, which reports nothing while it
/// works and must not be cut short.
pub(super) async fn stalled(progress: &Progress, limit: Duration, tick: Duration) {
    let mut last = progress.received.load(Ordering::Relaxed);
    let mut quiet = Duration::ZERO;
    loop {
        tokio::time::sleep(tick).await;
        if progress.downloaded.load(Ordering::Relaxed) {
            std::future::pending::<()>().await;
        }
        let now = progress.received.load(Ordering::Relaxed);
        if now == last {
            quiet += tick;
            if quiet >= limit {
                return;
            }
        } else {
            last = now;
            quiet = Duration::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_download_without_a_known_size_has_no_percent() {
        let progress = Progress::default();
        assert_eq!(progress.percent(), None, "nothing has arrived yet");

        progress.received.fetch_add(10, Ordering::Relaxed);
        assert_eq!(progress.percent(), None, "no total, no percentage");

        progress.total.store(100, Ordering::Relaxed);
        assert_eq!(progress.percent(), Some(10));
        assert_eq!(progress.install(InstallPhase::Downloading).total, Some(100));
    }

    #[tokio::test]
    async fn a_line_that_goes_quiet_is_given_up() {
        let progress = Progress::default();
        let gave_up = tokio::time::timeout(
            Duration::from_secs(5),
            stalled(&progress, Duration::from_millis(60), Duration::from_millis(10)),
        )
        .await;
        assert!(gave_up.is_ok(), "no byte for the whole limit");
    }

    #[tokio::test]
    async fn a_slow_line_that_keeps_moving_is_not_given_up() {
        // Windows sleeps in ~15 ms steps, so the limit is many ticks wide: the
        // test is about a moving counter, not about timer precision.
        let progress = Arc::new(Progress::default());
        let feeder = progress.clone();
        let feed = tokio::spawn(async move {
            loop {
                feeder.received.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let gave_up = tokio::time::timeout(
            Duration::from_millis(500),
            stalled(&progress, Duration::from_millis(300), Duration::from_millis(10)),
        )
        .await;
        feed.abort();
        assert!(gave_up.is_err(), "bytes kept arriving");
    }

    #[tokio::test]
    async fn the_install_after_the_download_is_never_cut_short() {
        let progress = Progress::default();
        progress.downloaded.store(true, Ordering::Relaxed);
        let gave_up = tokio::time::timeout(
            Duration::from_millis(300),
            stalled(&progress, Duration::from_millis(30), Duration::from_millis(10)),
        )
        .await;
        assert!(gave_up.is_err(), "the install reports no bytes and must be waited for");
    }
}
