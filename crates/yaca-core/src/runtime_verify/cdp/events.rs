//! Background CDP event pump: Fetch egress blocking, screencast backpressure,
//! console/exception capture, and network request/response tracking.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;

use crate::runtime_verify::security::{is_loopback_host, SecretScrubber};
use crate::runtime_verify::types::VerifyStreamEvent;

use super::transport::{CdpEvent, CdpTransport};

pub type StreamSink = Arc<dyn Fn(VerifyStreamEvent) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct NetRecord {
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub failed: bool,
    pub snippet: Option<String>,
}

/// Shared telemetry state mutated by the CDP event loop and queried during
/// post-action settle windows and deterministic UI audits.
pub struct CdpTelemetry {
    pub in_flight: AtomicUsize,
    pub quiescence_notify: Notify,
    pub console_errors: Mutex<Vec<String>>,
    pub console_warnings: Mutex<Vec<String>>,
    pub network_events: Mutex<Vec<NetRecord>>,
    pub network_5xx_count: AtomicUsize,
    pub egress_blocked: Mutex<Vec<String>>,
    pub latest_frame_id: AtomicU64,
    pub acked_frame_id: AtomicU64,
    pub ack_notify: Notify,
    pub viewer_attached: AtomicBool,
}

impl Default for CdpTelemetry {
    fn default() -> Self {
        CdpTelemetry {
            in_flight: AtomicUsize::new(0),
            quiescence_notify: Notify::new(),
            console_errors: Mutex::new(Vec::new()),
            console_warnings: Mutex::new(Vec::new()),
            network_events: Mutex::new(Vec::new()),
            network_5xx_count: AtomicUsize::new(0),
            egress_blocked: Mutex::new(Vec::new()),
            latest_frame_id: AtomicU64::new(0),
            acked_frame_id: AtomicU64::new(0),
            ack_notify: Notify::new(),
            viewer_attached: AtomicBool::new(false),
        }
    }
}

impl CdpTelemetry {
    pub fn mark_checkpoint(&self) -> (usize, usize, usize) {
        let errs = self.console_errors.lock().unwrap_or_else(|e| e.into_inner()).len();
        let warns = self.console_warnings.lock().unwrap_or_else(|e| e.into_inner()).len();
        let net = self.network_events.lock().unwrap_or_else(|e| e.into_inner()).len();
        (errs, warns, net)
    }

    pub fn ack_frame(&self, frame_id: u64) {
        self.viewer_attached.store(true, Ordering::Relaxed);
        let prev = self.acked_frame_id.load(Ordering::Relaxed);
        if frame_id > prev {
            self.acked_frame_id.store(frame_id, Ordering::Relaxed);
            self.ack_notify.notify_waiters();
        }
    }

    pub fn blocked_hosts(&self) -> Vec<String> {
        self.egress_blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn console_error_count(&self) -> usize {
        self.console_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn network_5xx_count(&self) -> usize {
        self.network_5xx_count.load(Ordering::Relaxed)
    }
}

struct PendingReq {
    method: String,
    url: String,
    started_at: Instant,
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_event_loop(
    transport: CdpTransport,
    telemetry: Arc<CdpTelemetry>,
    scrubber: Arc<SecretScrubber>,
    block_egress: bool,
    egress_allowlist: Vec<String>,
    on_event: StreamSink,
    stop: CancellationToken,
) {
    let mut rx = transport.subscribe();
    let allow_set: HashSet<String> = egress_allowlist
        .into_iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();

    tokio::spawn(async move {
        let mut reqs: HashMap<String, PendingReq> = HashMap::new();
        loop {
            let ev = tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                next = rx.recv() => match next {
                    Ok(ev) => ev,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
            };
            handle_event(
                ev,
                &transport,
                &telemetry,
                &scrubber,
                block_egress,
                &allow_set,
                &on_event,
                &mut reqs,
                &stop,
            )
            .await;
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn handle_event(
    ev: CdpEvent,
    transport: &CdpTransport,
    telemetry: &Arc<CdpTelemetry>,
    scrubber: &Arc<SecretScrubber>,
    block_egress: bool,
    allow_set: &HashSet<String>,
    on_event: &StreamSink,
    reqs: &mut HashMap<String, PendingReq>,
    stop: &CancellationToken,
) {
    match ev.method.as_str() {
        "Fetch.requestPaused" => {
            let req_id = ev.params.get("requestId").and_then(|v| v.as_str()).unwrap_or("");
            let url = ev
                .params
                .pointer("/request/url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let method = ev
                .params
                .pointer("/request/method")
                .and_then(|v| v.as_str())
                .unwrap_or("GET");
            if req_id.is_empty() {
                return;
            }
            if !block_egress || browser_url_allowed(url, method, allow_set) {
                transport.send_noreply("Fetch.continueRequest", json!({ "requestId": req_id }));
            } else {
                let host = extract_url_host(url).unwrap_or_else(|| url.to_string());
                {
                    let mut blocked = telemetry
                        .egress_blocked
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if !blocked.iter().any(|h| h == &host) {
                        blocked.push(host.clone());
                    }
                }
                transport.send_noreply(
                    "Fetch.failRequest",
                    json!({ "requestId": req_id, "errorReason": "BlockedByClient" }),
                );
                on_event(VerifyStreamEvent::EgressBlocked {
                    host,
                    source: "browser".into(),
                    ts_ms: now_ms(),
                });
            }
        }
        "Page.screencastFrame" => {
            let data = ev
                .params
                .get("data")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let session_id = ev
                .params
                .get("sessionId")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let width = ev
                .params
                .pointer("/metadata/deviceWidth")
                .and_then(|v| v.as_u64())
                .unwrap_or(1440) as u32;
            let height = ev
                .params
                .pointer("/metadata/deviceHeight")
                .and_then(|v| v.as_u64())
                .unwrap_or(900) as u32;
            if session_id == 0 || data.is_empty() {
                return;
            }
            let frame_id = telemetry.latest_frame_id.fetch_add(1, Ordering::Relaxed) + 1;
            on_event(VerifyStreamEvent::ScreencastFrame {
                jpeg_base64: data,
                width,
                height,
                session_frame_id: frame_id,
            });
            // Backpressure: ack promptly after viewer paints (or short fallback
            // when no UI viewer is attached so CDP does not stall).
            let t = telemetry.clone();
            let tr = transport.clone();
            let stop_ack = stop.clone();
            tokio::spawn(async move {
                let wait = if t.viewer_attached.load(Ordering::Relaxed) {
                    Duration::from_millis(1_500)
                } else {
                    Duration::from_millis(150)
                };
                let deadline = Instant::now() + wait;
                while t.acked_frame_id.load(Ordering::Relaxed) < frame_id
                    && Instant::now() < deadline
                    && !stop_ack.is_cancelled()
                {
                    let remain = deadline.saturating_duration_since(Instant::now());
                    let _ = tokio::time::timeout(remain, t.ack_notify.notified()).await;
                }
                tr.send_noreply(
                    "Page.screencastFrameAck",
                    json!({ "sessionId": session_id }),
                );
            });
        }
        "Runtime.consoleAPICalled" => {
            let level = ev
                .params
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("log")
                .to_string();
            let text = ev
                .params
                .get("args")
                .and_then(|v| v.as_array())
                .map(|args| {
                    args.iter()
                        .map(|a| {
                            a.get("value")
                                .map(|val| match val {
                                    Value::String(s) => s.clone(),
                                    other => other.to_string(),
                                })
                                .or_else(|| a.get("description").and_then(|d| d.as_str()).map(str::to_string))
                                .unwrap_or_default()
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let clean = scrubber.scrub(&text);
            if level == "error" || level == "assert" {
                let mut errs = telemetry
                    .console_errors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if errs.len() < 100 {
                    errs.push(clean.clone());
                }
            } else if level == "warning" {
                let mut warns = telemetry
                    .console_warnings
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if warns.len() < 100 {
                    warns.push(clean.clone());
                }
            }
            on_event(VerifyStreamEvent::ConsoleEvent { level, text: clean });
        }
        "Runtime.exceptionThrown" => {
            let raw = ev
                .params
                .pointer("/exceptionDetails/exception/description")
                .or_else(|| ev.params.pointer("/exceptionDetails/text"))
                .and_then(|v| v.as_str())
                .unwrap_or("Uncaught page error");
            let clean = scrubber.scrub(raw);
            {
                let mut errs = telemetry
                    .console_errors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if errs.len() < 100 {
                    errs.push(clean.clone());
                }
            }
            on_event(VerifyStreamEvent::ConsoleEvent {
                level: "pageerror".into(),
                text: clean,
            });
        }
        "Network.requestWillBeSent" => {
            let Some(req_id) = ev.params.get("requestId").and_then(|v| v.as_str()) else {
                return;
            };
            let url = ev
                .params
                .pointer("/request/url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let method = ev
                .params
                .pointer("/request/method")
                .and_then(|v| v.as_str())
                .unwrap_or("GET")
                .to_string();
            reqs.insert(
                req_id.to_string(),
                PendingReq {
                    method,
                    url,
                    started_at: Instant::now(),
                },
            );
            telemetry.in_flight.fetch_add(1, Ordering::Relaxed);
        }
        "Network.responseReceived" => {
            let Some(req_id) = ev.params.get("requestId").and_then(|v| v.as_str()) else {
                return;
            };
            let status = ev
                .params
                .pointer("/response/status")
                .and_then(|v| v.as_u64())
                .map(|s| s as u16);
            let url = ev
                .params
                .pointer("/response/url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let (method, duration_ms) = reqs
                .get(req_id)
                .map(|r| (r.method.clone(), Some(r.started_at.elapsed().as_millis() as u64)))
                .unwrap_or_else(|| ("GET".into(), None));
            let failed = status.is_some_and(|s| s >= 400);
            if status.is_some_and(|s| s >= 500) {
                telemetry.network_5xx_count.fetch_add(1, Ordering::Relaxed);
            }
            let snippet = if failed {
                let req_id_owned = req_id.to_string();
                let res = transport
                    .send(
                        "Network.getResponseBody",
                        json!({ "requestId": req_id_owned }),
                        Duration::from_millis(500),
                    )
                    .await;
                res.ok()
                    .and_then(|v| v.get("body").and_then(|b| b.as_str()).map(str::to_string))
                    .map(|b| {
                        let scrubbed = scrubber.scrub(&b);
                        truncate(&scrubbed, 200)
                    })
            } else {
                None
            };
            let clean_url = scrubber.scrub(&url);
            {
                let mut list = telemetry
                    .network_events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if list.len() < 300 {
                    list.push(NetRecord {
                        method: method.clone(),
                        url: clean_url.clone(),
                        status,
                        failed,
                        snippet,
                    });
                }
            }
            on_event(VerifyStreamEvent::NetworkEvent {
                method,
                url: clean_url,
                status,
                duration_ms,
                failed,
            });
        }
        "Network.loadingFinished" => {
            if let Some(req_id) = ev.params.get("requestId").and_then(|v| v.as_str()) {
                if reqs.remove(req_id).is_some() {
                    let prev = telemetry.in_flight.fetch_sub(1, Ordering::Relaxed);
                    if prev <= 1 {
                        telemetry.quiescence_notify.notify_waiters();
                    }
                }
            }
        }
        "Network.loadingFailed" => {
            if let Some(req_id) = ev.params.get("requestId").and_then(|v| v.as_str()) {
                if let Some(req) = reqs.remove(req_id) {
                    let prev = telemetry.in_flight.fetch_sub(1, Ordering::Relaxed);
                    if prev <= 1 {
                        telemetry.quiescence_notify.notify_waiters();
                    }
                    let clean_url = scrubber.scrub(&req.url);
                    let err_text = ev
                        .params
                        .get("errorText")
                        .and_then(|v| v.as_str())
                        .unwrap_or("failed");
                    let blocked = ev.params.get("blockedReason").is_some()
                        || err_text.contains("ERR_BLOCKED_BY_CLIENT");
                    if !blocked && !clean_url.starts_with("data:") {
                        telemetry.network_5xx_count.fetch_add(1, Ordering::Relaxed);
                    }
                    on_event(VerifyStreamEvent::NetworkEvent {
                        method: req.method,
                        url: clean_url,
                        status: None,
                        duration_ms: Some(req.started_at.elapsed().as_millis() as u64),
                        failed: !blocked,
                    });
                }
            }
        }
        _ => {}
    }
}

pub fn browser_url_allowed(url: &str, method: &str, allowlist: &HashSet<String>) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("data:")
        || lower.starts_with("blob:")
        || lower.starts_with("about:")
        || lower.starts_with("chrome:")
    {
        return true;
    }
    let Some(host) = extract_url_host(url) else {
        return false;
    };
    if is_loopback_host(&host) {
        return true;
    }
    let read_only = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    read_only
        && allowlist.iter().any(|allowed| {
            if let Some(suffix) = allowed.strip_prefix("*.") {
                host == suffix || host.ends_with(&format!(".{suffix}"))
            } else {
                host == *allowed
            }
        })
}

pub fn extract_url_host(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = crate::runtime_verify::security::extract_host(host_port);
    (!host.is_empty()).then_some(host)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
