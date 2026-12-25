//! Client-side adaptive rate pacer for Google Vertex AI (AIMD + concurrency cap).
//!
//! Only attached to Vertex providers (`google-vertex` or a manually added
//! Vertex AI endpoint). All agents and subagents targeting the same Vertex
//! provider share one `VertexPacer` via the process-wide registry so a `429` or
//! `503` puts every concurrent caller on the same cooldown.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::Stream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;
use crate::provider::cloud;
use crate::provider::registry::ProviderSpec;
use crate::provider::ProviderStream;

/// Maximum concurrent in-flight Vertex HTTP requests / streams per provider.
pub const MAX_CONCURRENCY: usize = 2;
/// Minimum interval between starts of two consecutive Vertex requests.
pub const BASE_INTERVAL: Duration = Duration::from_millis(1200);
/// Upper bound on the adaptive interval after repeated rate-limit signals.
pub const MAX_INTERVAL: Duration = Duration::from_secs(15);
/// Consecutive successful responses needed before reducing the interval.
pub const RECOVERY_SUCCESSES: u32 = 2;
/// Amount shaved off `current_interval` per recovery window.
pub const RECOVERY_STEP: Duration = Duration::from_millis(500);

#[derive(Debug)]
struct PacerState {
    current_interval: Duration,
    next_allowed: Instant,
    consecutive_ok: u32,
}

impl PacerState {
    fn new(now: Instant) -> Self {
        Self {
            current_interval: BASE_INTERVAL,
            next_allowed: now,
            consecutive_ok: 0,
        }
    }
}

/// Adaptive request pacer combining a concurrency semaphore with AIMD pacing
/// and a shared cooldown timestamp.
pub struct VertexPacer {
    semaphore: Arc<Semaphore>,
    state: Mutex<PacerState>,
}

impl std::fmt::Debug for VertexPacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VertexPacer")
            .field("available_permits", &self.semaphore.available_permits())
            .finish()
    }
}

impl VertexPacer {
    pub fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENCY)),
            state: Mutex::new(PacerState::new(Instant::now())),
        }
    }

    /// Acquires a concurrency slot and waits until the shared pacing window
    /// allows the next request to start.
    ///
    /// Never holds the internal `Mutex` across `.await`. If `cancel` fires
    /// while waiting for a permit or sleeping until `slot`, the permit is
    /// dropped automatically.
    pub async fn acquire(
        &self,
        cancel: Option<&CancellationToken>,
    ) -> Result<OwnedSemaphorePermit, ProviderError> {
        let permit = match cancel {
            Some(token) => {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => {
                        return Err(ProviderError::Network("cancelled".into()));
                    }
                    res = Arc::clone(&self.semaphore).acquire_owned() => {
                        res.map_err(|_| ProviderError::Network("vertex pacer closed".into()))?
                    }
                }
            }
            None => Arc::clone(&self.semaphore)
                .acquire_owned()
                .await
                .map_err(|_| ProviderError::Network("vertex pacer closed".into()))?,
        };

        let (now, slot) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let slot = state.next_allowed.max(now);
            state.next_allowed = slot + state.current_interval;
            (now, slot)
        };

        if slot > now {
            match cancel {
                Some(token) => {
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => {
                            drop(permit);
                            return Err(ProviderError::Network("cancelled".into()));
                        }
                        _ = tokio::time::sleep_until(slot) => {}
                    }
                }
                None => tokio::time::sleep_until(slot).await,
            }
        }

        Ok(permit)
    }

    /// Records a `429` or `503` response.
    ///
    /// Callers must drop their `OwnedSemaphorePermit` before calling this (and
    /// before sleeping) so a waiting retry never occupies a concurrency slot.
    pub fn on_rate_limit(&self, backoff: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.consecutive_ok = 0;
        state.current_interval = state.current_interval.saturating_mul(2).min(MAX_INTERVAL);
        let resume_at = Instant::now() + backoff;
        if resume_at > state.next_allowed {
            state.next_allowed = resume_at;
        }
    }

    /// Records a successful HTTP 2xx response and gently lowers the pacing
    /// interval after `RECOVERY_SUCCESSES` consecutive successes.
    pub fn on_success(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.consecutive_ok = state.consecutive_ok.saturating_add(1);
        if state.consecutive_ok >= RECOVERY_SUCCESSES && state.current_interval > BASE_INTERVAL {
            state.current_interval = state
                .current_interval
                .saturating_sub(RECOVERY_STEP)
                .max(BASE_INTERVAL);
            state.consecutive_ok = 0;
        }
    }

    #[cfg(test)]
    pub(crate) fn current_interval(&self) -> Duration {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current_interval
    }

    #[cfg(test)]
    pub(crate) fn available_permits(&self) -> usize {
        self.semaphore.available_permits()
    }
}

impl Default for VertexPacer {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns `true` only for Google Vertex providers (built-in `google-vertex`
/// or a manually configured Vertex AI OpenAI-compatible endpoint).
pub fn is_vertex_provider(spec: &ProviderSpec) -> bool {
    if spec.id == cloud::GOOGLE_VERTEX_ID {
        return true;
    }
    cloud::is_vertex_url(&spec.base_url) || is_vertex_rep_openapi_url(&spec.base_url)
}

fn is_vertex_rep_openapi_url(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    host.to_ascii_lowercase().ends_with(".rep.googleapis.com")
        && url.path().contains("/endpoints/openapi")
}

/// Computes the shared registry key for a Vertex provider so the main agent and
/// all parallel subagents hitting the same endpoint share one pacer & cooldown.
pub fn pacer_key(spec: &ProviderSpec) -> String {
    if let Ok(url) = reqwest::Url::parse(&spec.base_url) {
        if let Some(host) = url.host_str() {
            let host = host.to_ascii_lowercase();
            let segments: Vec<&str> = url
                .path_segments()
                .map(|s| s.collect())
                .unwrap_or_default();
            if let Some(idx) = segments.iter().position(|s| *s == "projects") {
                if let Some(project) = segments.get(idx + 1).filter(|p| !p.is_empty()) {
                    return format!("{host}/projects/{}", project.to_ascii_lowercase());
                }
            }
        }
    }
    spec.id.to_ascii_lowercase()
}

fn registry() -> &'static Mutex<HashMap<String, Arc<VertexPacer>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<VertexPacer>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the shared [`VertexPacer`] for the given Vertex provider spec.
pub fn pacer_for(spec: &ProviderSpec) -> Arc<VertexPacer> {
    let key = pacer_key(spec);
    let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(map.entry(key).or_insert_with(|| Arc::new(VertexPacer::new())))
}

/// Wraps a `ProviderStream` so the `OwnedSemaphorePermit` stays held until the
/// response stream finishes or is dropped/cancelled.
pub struct PermitStream {
    inner: ProviderStream,
    _permit: OwnedSemaphorePermit,
}

impl PermitStream {
    pub fn new(inner: ProviderStream, permit: OwnedSemaphorePermit) -> Self {
        Self {
            inner,
            _permit: permit,
        }
    }
}

impl Stream for PermitStream {
    type Item = Result<crate::provider::ProviderEvent, ProviderError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::registry::{Protocol, Providers};
    use std::collections::BTreeMap;

    fn spec(id: &str, base_url: &str) -> ProviderSpec {
        ProviderSpec {
            id: id.into(),
            display_name: id.into(),
            protocol: Protocol::OpenAi,
            base_url: base_url.into(),
            headers: BTreeMap::new(),
            models: vec![],
            openrouter_routing: None,
            priority_paygo: false,
        }
    }

    #[test]
    fn is_vertex_provider_matches_only_vertex() {
        assert!(is_vertex_provider(&spec(
            cloud::GOOGLE_VERTEX_ID,
            cloud::VERTEX_DEFAULT_BASE_URL
        )));
        assert!(is_vertex_provider(&spec(
            "custom-v",
            &cloud::vertex_base_url("p", "global")
        )));
        assert!(is_vertex_provider(&spec(
            "custom-rep",
            &cloud::vertex_base_url("p", "us")
        )));
        assert!(is_vertex_provider(&spec(
            "custom-region",
            &cloud::vertex_base_url("p", "europe-west4")
        )));

        assert!(!is_vertex_provider(&ProviderSpec::openai()));
        assert!(!is_vertex_provider(&ProviderSpec::anthropic()));
        let defaults = Providers::default();
        for p in &defaults.list {
            if p.id != cloud::GOOGLE_VERTEX_ID {
                assert!(!is_vertex_provider(p), "unexpected vertex match for {}", p.id);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn consecutive_requests_respect_base_interval() {
        let pacer = VertexPacer::new();
        let t0 = Instant::now();
        let p1 = pacer.acquire(None).await.unwrap();
        drop(p1);
        let p2 = pacer.acquire(None).await.unwrap();
        let elapsed = t0.elapsed();
        drop(p2);
        assert!(
            elapsed >= BASE_INTERVAL,
            "expected >= {BASE_INTERVAL:?}, got {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn semaphore_limits_max_concurrency_to_two() {
        let pacer = Arc::new(VertexPacer::new());
        let p1 = pacer.acquire(None).await.unwrap();
        let p2 = pacer.acquire(None).await.unwrap();
        assert_eq!(pacer.available_permits(), 0);

        let pacer_bg = Arc::clone(&pacer);
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started_bg = Arc::clone(&started);
        let handle = tokio::spawn(async move {
            let _p3 = pacer_bg.acquire(None).await.unwrap();
            started_bg.store(true, std::sync::atomic::Ordering::SeqCst);
        });

        tokio::time::advance(Duration::from_secs(5)).await;
        tokio::task::yield_now().await;
        assert!(
            !started.load(std::sync::atomic::Ordering::SeqCst),
            "third caller must wait while two permits are held"
        );

        drop(p1);
        tokio::task::yield_now().await;
        tokio::time::advance(BASE_INTERVAL).await;
        handle.await.unwrap();
        assert!(started.load(std::sync::atomic::Ordering::SeqCst));
        drop(p2);
    }

    #[tokio::test(start_paused = true)]
    async fn rate_limit_sets_shared_cooldown_and_doubles_interval_up_to_cap() {
        let pacer = Arc::new(VertexPacer::new());
        pacer.on_rate_limit(Duration::from_secs(8));
        assert_eq!(pacer.current_interval(), BASE_INTERVAL * 2);

        let t0 = Instant::now();
        let p = pacer.acquire(None).await.unwrap();
        let waited = t0.elapsed();
        drop(p);
        assert!(
            waited >= Duration::from_secs(8),
            "expected shared cooldown wait >= 8s, got {waited:?}"
        );

        for _ in 0..10 {
            pacer.on_rate_limit(Duration::from_secs(1));
        }
        assert_eq!(pacer.current_interval(), MAX_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn consecutive_successes_step_interval_back_down_to_base() {
        let pacer = VertexPacer::new();
        pacer.on_rate_limit(Duration::from_secs(0));
        assert_eq!(pacer.current_interval(), BASE_INTERVAL * 2);

        pacer.on_success();
        assert_eq!(pacer.current_interval(), BASE_INTERVAL * 2);
        pacer.on_success();
        assert_eq!(
            pacer.current_interval(),
            BASE_INTERVAL * 2 - RECOVERY_STEP
        );

        for _ in 0..20 {
            pacer.on_success();
        }
        assert_eq!(pacer.current_interval(), BASE_INTERVAL);
    }
}
