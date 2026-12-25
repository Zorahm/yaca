//! Opening a stream, and trying again when the provider says to (§5.10).
//!
//! Apart from the turn because the turn is not the only one asking: a
//! subagent talks to the same provider and meets the same 429s.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;
use crate::event::AgentEvent;
use crate::provider::{Provider, ProviderRequest, ProviderStream};

/// Total attempts including the initial request (6 retry pauses:
/// base caps `2s -> 4s -> 8s -> 16s -> 32s -> 60s`).
pub(crate) const MAX_ATTEMPTS: u32 = 7;

/// Upper bound on a server-supplied `Retry-After` header so a misbehaving
/// endpoint cannot stall an agent indefinitely.
pub(crate) const MAX_RETRY_AFTER: Duration = Duration::from_secs(120);

/// `scheduled` is told about each wait, as the event §5.10 draws a line from.
pub(crate) async fn open(
    provider: &dyn Provider,
    request: ProviderRequest,
    cancel: &CancellationToken,
    scheduled: impl Fn(AgentEvent),
) -> Result<ProviderStream, ProviderError> {
    let mut attempt = 1;
    loop {
        if cancel.is_cancelled() {
            return Err(ProviderError::Network("cancelled".into()));
        }
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ProviderError::Network("cancelled".into())),
            res = provider.stream(request.clone()) => res,
        };
        match outcome {
            Ok(stream) => return Ok(stream),
            Err(err) if err.is_retryable() && attempt < MAX_ATTEMPTS => {
                let delay = backoff(attempt, retry_after(&err));
                if matches!(err, ProviderError::Http { status: 429 | 503, .. }) {
                    // Synchronize shared provider cooldown (e.g. VertexPacer)
                    // without causing the current retrying task to sleep twice.
                    provider.on_rate_limit(delay);
                }
                scheduled(AgentEvent::RetryScheduled {
                    attempt: attempt + 1,
                    of: MAX_ATTEMPTS,
                    delay_ms: delay.as_millis() as u32,
                    reason: err.to_string(),
                });
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(err),
                    _ = tokio::time::sleep(delay) => {}
                }
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Backoff duration for retrying a mid-stream disconnect or transient error.
pub(crate) fn stream_backoff(attempt: u32, err: &ProviderError) -> Duration {
    backoff(attempt, retry_after(err))
}

fn retry_after(err: &ProviderError) -> Option<Duration> {
    match err {
        ProviderError::Http { retry_after_s, .. } => retry_after_s.map(Duration::from_secs),
        _ => None,
    }
}

/// Truncated exponential backoff with Equal Jitter (`[cap/2, cap]`) combined
/// with `Retry-After` via `max(computed, hinted.min(120s))`.
fn backoff(attempt: u32, hinted: Option<Duration>) -> Duration {
    backoff_with_jitter(attempt, hinted, jitter_unit())
}

fn backoff_with_jitter(attempt: u32, hinted: Option<Duration>, unit: f64) -> Duration {
    let cap_secs = 2u64.saturating_pow(attempt.clamp(1, 6)).min(60);
    let half_ms = (cap_secs * 1000) / 2;
    let clamped = unit.clamp(0.0, 1.0);
    let jitter_ms = (clamped * (half_ms as f64)).round() as u64;
    let computed = Duration::from_millis(half_ms + jitter_ms);
    match hinted {
        Some(d) => computed.max(d.min(MAX_RETRY_AFTER)),
        None => computed,
    }
}

/// Dependency-free uniform pseudo-random value in `[0.0, 1.0]`.
fn jitter_unit() -> f64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // SplitMix64 finalizer
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x as f64) / (u64::MAX as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::AtomicU32;
    use std::sync::Arc;

    struct HangingProvider;

    #[async_trait]
    impl Provider for HangingProvider {
        fn name(&self) -> &str {
            "hanging"
        }

        async fn stream(&self, _req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
            std::future::pending::<()>().await;
            unreachable!()
        }
    }

    struct RateLimitedProvider {
        calls: AtomicU32,
        notified: Arc<AtomicU32>,
    }

    #[async_trait]
    impl Provider for RateLimitedProvider {
        fn name(&self) -> &str {
            "limited"
        }

        async fn stream(&self, _req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::Http {
                status: 429,
                message: "too many requests".into(),
                retry_after_s: Some(30),
            })
        }

        fn on_rate_limit(&self, _backoff: Duration) {
            self.notified.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn sample_req() -> ProviderRequest {
        ProviderRequest {
            model: "m".into(),
            system: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 100,
            effort: None,
            thinking: false,
        }
    }

    #[test]
    fn equal_jitter_backoff_follows_truncated_schedule() {
        let expected_caps_ms = [
            (1, 1_000, 2_000),
            (2, 2_000, 4_000),
            (3, 4_000, 8_000),
            (4, 8_000, 16_000),
            (5, 16_000, 32_000),
            (6, 30_000, 60_000),
            (7, 30_000, 60_000),
            (20, 30_000, 60_000),
        ];
        for (attempt, min_ms, max_ms) in expected_caps_ms {
            assert_eq!(
                backoff_with_jitter(attempt, None, 0.0),
                Duration::from_millis(min_ms),
                "min bound mismatch for attempt {attempt}"
            );
            assert_eq!(
                backoff_with_jitter(attempt, None, 1.0),
                Duration::from_millis(max_ms),
                "max bound mismatch for attempt {attempt}"
            );
            let actual = backoff(attempt, None);
            assert!(
                actual >= Duration::from_millis(min_ms)
                    && actual <= Duration::from_millis(max_ms),
                "attempt {attempt}: {actual:?} outside [{min_ms}ms, {max_ms}ms]"
            );
        }
    }

    #[test]
    fn retry_after_uses_max_and_clamps_at_120s() {
        // Shorter Retry-After does not undercut computed backoff.
        assert_eq!(
            backoff_with_jitter(4, Some(Duration::from_secs(3)), 1.0),
            Duration::from_secs(16)
        );
        // Longer Retry-After wins over computed backoff.
        assert_eq!(
            backoff_with_jitter(1, Some(Duration::from_secs(45)), 0.0),
            Duration::from_secs(45)
        );
        // Huge Retry-After is clamped to 120s.
        assert_eq!(
            backoff_with_jitter(1, Some(Duration::from_secs(999)), 1.0),
            MAX_RETRY_AFTER
        );
    }

    #[tokio::test]
    async fn cancelling_interrupts_a_hung_stream_open() {
        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            stopper.cancel();
        });
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            open(&HangingProvider, sample_req(), &cancel, |_| {}),
        )
        .await;
        assert!(result.is_ok(), "open did not stop when cancelled");
        assert!(result.unwrap().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_interrupts_retry_sleep_immediately() {
        let cancel = CancellationToken::new();
        let notified = Arc::new(AtomicU32::new(0));
        let provider = RateLimitedProvider {
            calls: AtomicU32::new(0),
            notified: Arc::clone(&notified),
        };
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            stopper.cancel();
        });

        let start = tokio::time::Instant::now();
        let events = std::sync::Mutex::new(Vec::new());
        let res = open(&provider, sample_req(), &cancel, |ev| {
            events.lock().unwrap().push(ev);
        })
        .await;
        assert!(res.is_err());
        assert_eq!(notified.load(Ordering::SeqCst), 1);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "cancel should abort 30s retry sleep immediately, elapsed {:?}",
            start.elapsed()
        );
        let captured = events.into_inner().unwrap();
        assert_eq!(captured.len(), 1);
        assert!(matches!(
            captured[0],
            AgentEvent::RetryScheduled {
                attempt: 2,
                of: MAX_ATTEMPTS,
                ..
            }
        ));
    }
}
