//! Minimal native Rust CDP browser driver for Yaca Verify (Mini-CUA).

pub mod a11y;
pub mod audit;
pub mod discovery;
pub mod events;
pub mod transport;
pub mod visual;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;
use crate::process::job::JobGuard;
use crate::runtime_verify::process_runner::{kill_tree_force, kill_tree_graceful};
use crate::runtime_verify::security::SecretScrubber;
use crate::runtime_verify::types::VerifyStreamEvent;

use self::a11y::{bbox_from_box_model, dom_delta, format_snapshot, parse_ax_tree, ElementRef};
use self::audit::{DomAuditResult, AUDIT_JS, FREEZE_ANIMATIONS_JS};
use self::discovery::DiscoveredBrowser;
use self::events::{spawn_event_loop, CdpTelemetry, StreamSink};
use self::transport::{discover_page_ws_url, CdpTransport};

const CDP_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default)]
pub struct StorageState {
    pub cookies: Vec<Value>,
    pub local_storage: HashMap<String, Vec<(String, String)>>,
}

pub struct BrowserOptions {
    pub session_id: String,
    pub proxy_url: Option<String>,
    pub block_egress: bool,
    pub egress_allowlist: Vec<String>,
    pub freeze_animations: bool,
    pub scrubber: Arc<SecretScrubber>,
    pub on_event: StreamSink,
}

pub struct RustCdpDriver {
    child: Option<Child>,
    pid: Option<u32>,
    #[allow(dead_code)]
    job: Option<JobGuard>,
    profile_dir: PathBuf,
    transport: CdpTransport,
    telemetry: Arc<CdpTelemetry>,
    on_event: StreamSink,
    stop: CancellationToken,
    last_refs: Vec<ElementRef>,
    current_url: String,
    viewport_width: u32,
    viewport_height: u32,
    current_theme: String,
    freeze_animations: bool,
    storage_state: StorageState,
    baselines: HashMap<String, Vec<u8>>,
}

impl RustCdpDriver {
    /// Launches a Chromium-family browser, connects via CDP WebSocket, enables
    /// egress blocking and screencast streaming, and returns a ready driver.
    pub async fn launch(
        browser: &DiscoveredBrowser,
        opts: BrowserOptions,
    ) -> Result<Self, CoreError> {
        let profile_dir = discovery::profile_dir(&opts.session_id);
        let _ = std::fs::create_dir_all(&profile_dir);

        let (mut child, pid, job, debug_port) =
            spawn_browser_with_linux_retry(browser, &profile_dir, opts.proxy_url.as_deref())
                .await?;

        let ws_url = match discover_page_ws_url(debug_port).await {
            Ok(url) => url,
            Err(err) => {
                if let Some(id) = pid {
                    kill_tree_force(id);
                }
                let _ = child.wait().await;
                let _ = std::fs::remove_dir_all(&profile_dir);
                return Err(err);
            }
        };
        let transport = CdpTransport::connect(&ws_url).await?;
        let telemetry = Arc::new(CdpTelemetry::default());
        let stop = CancellationToken::new();

        spawn_event_loop(
            transport.clone(),
            telemetry.clone(),
            opts.scrubber,
            opts.block_egress,
            opts.egress_allowlist,
            opts.on_event.clone(),
            stop.clone(),
        );

        // Enable minimal required CDP domains.
        let _ = transport.send("Page.enable", json!({}), CDP_TIMEOUT).await;
        let _ = transport.send("DOM.enable", json!({}), CDP_TIMEOUT).await;
        let _ = transport.send("Accessibility.enable", json!({}), CDP_TIMEOUT).await;
        let _ = transport.send("Runtime.enable", json!({}), CDP_TIMEOUT).await;
        let _ = transport.send("Network.enable", json!({}), CDP_TIMEOUT).await;
        if opts.block_egress {
            let _ = transport
                .send(
                    "Fetch.enable",
                    json!({ "patterns": [{ "urlPattern": "*", "requestStage": "Request" }] }),
                    CDP_TIMEOUT,
                )
                .await;
        }
        if opts.freeze_animations {
            let _ = transport
                .send(
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({ "source": FREEZE_ANIMATIONS_JS }),
                    CDP_TIMEOUT,
                )
                .await;
            let _ = transport
                .send(
                    "Emulation.setEmulatedMedia",
                    json!({ "features": [{ "name": "prefers-reduced-motion", "value": "reduce" }] }),
                    CDP_TIMEOUT,
                )
                .await;
        }
        let _ = transport
            .send(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 65, "maxWidth": 1440, "maxHeight": 900, "everyNthFrame": 1 }),
                CDP_TIMEOUT,
            )
            .await;

        Ok(RustCdpDriver {
            child: Some(child),
            pid,
            job,
            profile_dir,
            transport,
            telemetry,
            on_event: opts.on_event,
            stop,
            last_refs: Vec::new(),
            current_url: String::new(),
            viewport_width: 1440,
            viewport_height: 900,
            current_theme: "light".into(),
            freeze_animations: opts.freeze_animations,
            storage_state: StorageState::default(),
            baselines: HashMap::new(),
        })
    }

    pub fn telemetry(&self) -> &Arc<CdpTelemetry> {
        &self.telemetry
    }

    pub fn ack_frame(&self, frame_id: u64) {
        self.telemetry.ack_frame(frame_id);
    }

    pub fn blocked_hosts(&self) -> Vec<String> {
        self.telemetry.blocked_hosts()
    }

    pub fn current_url(&self) -> &str {
        &self.current_url
    }

    pub fn viewport(&self) -> (u32, u32) {
        (self.viewport_width, self.viewport_height)
    }

    pub fn theme(&self) -> &str {
        &self.current_theme
    }

    pub fn set_baseline(&mut self, key: String, png: Vec<u8>) {
        self.baselines.insert(key, png);
    }

    pub fn get_baseline(&self, key: &str) -> Option<&[u8]> {
        self.baselines.get(key).map(Vec::as_slice)
    }

    /// Navigates to `url`, waits for settle, and returns compact telemetry.
    pub async fn open(&mut self, url: &str) -> Result<String, CoreError> {
        let before_url = self.current_url.clone();
        let before_refs = self.last_refs.clone();
        let mark = self.telemetry.mark_checkpoint();

        (self.on_event)(VerifyStreamEvent::AgentActionOverlay {
            action: "open".into(),
            label: url.to_string(),
            x: None,
            y: None,
            bbox: None,
        });

        self.transport
            .send("Page.navigate", json!({ "url": url }), CDP_TIMEOUT)
            .await?;
        self.settle().await;
        if self.freeze_animations {
            let _ = self.eval_js(FREEZE_ANIMATIONS_JS).await;
        }
        let after_refs = self.refresh_snapshot().await;
        self.restore_origin_storage().await;

        Ok(self.format_action_telemetry(
            &format!("open(\"{url}\")"),
            &before_url,
            mark,
            &before_refs,
            &after_refs,
        ))
    }

    pub async fn snapshot(&mut self) -> Result<String, CoreError> {
        let refs = self.refresh_snapshot().await;
        let title = self
            .eval_js("document.title || ''")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        Ok(format_snapshot(&self.current_url, &title, &refs))
    }

    pub async fn click(
        &mut self,
        ref_id: Option<&str>,
        x: Option<f64>,
        y: Option<f64>,
    ) -> Result<String, CoreError> {
        let (cx, cy, label, bbox) = self.resolve_point(ref_id, x, y).await?;
        let before_url = self.current_url.clone();
        let before_refs = self.last_refs.clone();
        let mark = self.telemetry.mark_checkpoint();

        (self.on_event)(VerifyStreamEvent::AgentActionOverlay {
            action: "click".into(),
            label: label.clone(),
            x: Some(cx),
            y: Some(cy),
            bbox,
        });

        self.dispatch_click(cx, cy).await?;
        self.settle().await;
        let after_refs = self.refresh_snapshot().await;

        Ok(self.format_action_telemetry(
            &format!("click({label})"),
            &before_url,
            mark,
            &before_refs,
            &after_refs,
        ))
    }

    pub async fn type_text(
        &mut self,
        ref_id: Option<&str>,
        x: Option<f64>,
        y: Option<f64>,
        text: &str,
        submit: bool,
    ) -> Result<String, CoreError> {
        let (cx, cy, label, bbox) = self.resolve_point(ref_id, x, y).await?;
        let before_url = self.current_url.clone();
        let before_refs = self.last_refs.clone();
        let mark = self.telemetry.mark_checkpoint();

        (self.on_event)(VerifyStreamEvent::AgentActionOverlay {
            action: "type".into(),
            label: label.clone(),
            x: Some(cx),
            y: Some(cy),
            bbox,
        });

        self.dispatch_click(cx, cy).await?;
        self.transport
            .send("Input.insertText", json!({ "text": text }), CDP_TIMEOUT)
            .await?;
        if submit {
            self.dispatch_key("Enter").await?;
        }
        self.settle().await;
        let after_refs = self.refresh_snapshot().await;

        Ok(self.format_action_telemetry(
            &format!("type({label})"),
            &before_url,
            mark,
            &before_refs,
            &after_refs,
        ))
    }

    pub async fn press_key(&mut self, key: &str) -> Result<String, CoreError> {
        let before_url = self.current_url.clone();
        let before_refs = self.last_refs.clone();
        let mark = self.telemetry.mark_checkpoint();

        (self.on_event)(VerifyStreamEvent::AgentActionOverlay {
            action: "press".into(),
            label: key.to_string(),
            x: None,
            y: None,
            bbox: None,
        });

        self.dispatch_key(key).await?;
        self.settle().await;
        let after_refs = self.refresh_snapshot().await;

        Ok(self.format_action_telemetry(
            &format!("press(\"{key}\")"),
            &before_url,
            mark,
            &before_refs,
            &after_refs,
        ))
    }

    pub async fn scroll(&mut self, direction: &str) -> Result<String, CoreError> {
        let (dx, dy) = match direction.to_ascii_lowercase().as_str() {
            "up" => (0.0, -500.0),
            "left" => (-400.0, 0.0),
            "right" => (400.0, 0.0),
            _ => (0.0, 500.0),
        };
        (self.on_event)(VerifyStreamEvent::AgentActionOverlay {
            action: "scroll".into(),
            label: direction.to_string(),
            x: None,
            y: None,
            bbox: None,
        });
        let _ = self
            .transport
            .send(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseWheel",
                    "x": (self.viewport_width as f64) / 2.0,
                    "y": (self.viewport_height as f64) / 2.0,
                    "deltaX": dx,
                    "deltaY": dy
                }),
                CDP_TIMEOUT,
            )
            .await?;
        self.settle().await;
        Ok(format!("Scrolled {direction} on {}", self.current_url))
    }

    pub async fn set_viewport(
        &mut self,
        width: Option<u32>,
        height: Option<u32>,
        theme: Option<&str>,
    ) -> Result<(), CoreError> {
        if let (Some(w), Some(h)) = (width, height) {
            self.viewport_width = w.clamp(200, 4096);
            self.viewport_height = h.clamp(200, 4096);
            self.transport
                .send(
                    "Emulation.setDeviceMetricsOverride",
                    json!({
                        "width": self.viewport_width,
                        "height": self.viewport_height,
                        "deviceScaleFactor": 1,
                        "mobile": self.viewport_width < 600
                    }),
                    CDP_TIMEOUT,
                )
                .await?;
        }
        if let Some(theme) = theme {
            let color_scheme = if theme.eq_ignore_ascii_case("dark") {
                "dark"
            } else {
                "light"
            };
            self.current_theme = color_scheme.into();
            let mut features = vec![json!({ "name": "prefers-color-scheme", "value": color_scheme })];
            if self.freeze_animations {
                features.push(json!({ "name": "prefers-reduced-motion", "value": "reduce" }));
            }
            self.transport
                .send(
                    "Emulation.setEmulatedMedia",
                    json!({ "features": features }),
                    CDP_TIMEOUT,
                )
                .await?;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        Ok(())
    }

    pub async fn capture_png(&self, full_page: bool) -> Result<Vec<u8>, CoreError> {
        let res = self
            .transport
            .send(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "captureBeyondViewport": full_page
                }),
                CDP_TIMEOUT,
            )
            .await?;
        let data = res
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoreError::Config("screenshot response missing image data".into()))?;
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| CoreError::Config(format!("invalid screenshot base64: {e}")))
    }

    pub async fn capture_som_png(&mut self) -> Result<Vec<u8>, CoreError> {
        let refs = self.refresh_snapshot().await;
        let png = self.capture_png(false).await?;
        visual::render_som(&png, &refs).map_err(CoreError::Config)
    }

    pub async fn run_audit(&mut self) -> Result<DomAuditResult, CoreError> {
        let val = self.eval_js(AUDIT_JS).await?;
        let res = DomAuditResult::from_cdp(&val);
        if !res.url.is_empty() {
            self.current_url = res.url.clone();
        }
        Ok(res)
    }

    /// Saves cookies and current origin `localStorage` into memory for reuse
    /// across restart/fix rounds (§6.6).
    pub async fn capture_storage_state(&mut self) {
        if let Ok(res) = self
            .transport
            .send("Storage.getCookies", json!({}), CDP_TIMEOUT)
            .await
        {
            if let Some(cookies) = res.get("cookies").and_then(|v| v.as_array()) {
                self.storage_state.cookies = cookies.clone();
            }
        }
        if let Ok(val) = self
            .eval_js("({ origin: location.origin, entries: Object.entries(localStorage) })")
            .await
        {
            if let (Some(origin), Some(entries)) = (
                val.get("origin").and_then(|v| v.as_str()),
                val.get("entries").and_then(|v| v.as_array()),
            ) {
                let pairs: Vec<(String, String)> = entries
                    .iter()
                    .filter_map(|arr| {
                        let a = arr.as_array()?;
                        Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string()))
                    })
                    .collect();
                if !origin.is_empty() && origin != "null" && !pairs.is_empty() {
                    self.storage_state
                        .local_storage
                        .insert(origin.to_string(), pairs);
                }
            }
        }
    }

    pub async fn restore_storage_state(&mut self) {
        if !self.storage_state.cookies.is_empty() {
            let _ = self
                .transport
                .send(
                    "Storage.setCookies",
                    json!({ "cookies": self.storage_state.cookies }),
                    CDP_TIMEOUT,
                )
                .await;
        }
        self.restore_origin_storage().await;
    }

    async fn restore_origin_storage(&self) {
        if self.storage_state.local_storage.is_empty() {
            return;
        }
        let Ok(origin_val) = self.eval_js("location.origin").await else {
            return;
        };
        let Some(origin) = origin_val.as_str() else {
            return;
        };
        let Some(pairs) = self.storage_state.local_storage.get(origin) else {
            return;
        };
        let json_pairs = serde_json::to_string(pairs).unwrap_or_else(|_| "[]".into());
        let js = format!(
            "(function(){{ for (const [k,v] of {json_pairs}) {{ if (localStorage.getItem(k) === null) localStorage.setItem(k, v); }} }})()"
        );
        let _ = self.eval_js(&js).await;
    }

    async fn eval_js(&self, expr: &str) -> Result<Value, CoreError> {
        let res = self
            .transport
            .send(
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
                CDP_TIMEOUT,
            )
            .await?;
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    async fn resolve_point(
        &mut self,
        ref_id: Option<&str>,
        x: Option<f64>,
        y: Option<f64>,
    ) -> Result<(f64, f64, String, Option<[f64; 4]>), CoreError> {
        if let Some(id) = ref_id.map(str::trim).filter(|s| !s.is_empty()) {
            let found = self.last_refs.iter().find(|r| r.ref_id == id).cloned();
            let Some(mut el) = found else {
                return Err(CoreError::Config(format!(
                    "unknown element ref `{id}`; run verify_browser snapshot first"
                )));
            };
            if let Some(backend_id) = el.backend_dom_node_id {
                let _ = self
                    .transport
                    .send(
                        "DOM.scrollIntoViewIfNeeded",
                        json!({ "backendNodeId": backend_id }),
                        Duration::from_millis(800),
                    )
                    .await;
                if let Ok(model) = self
                    .transport
                    .send(
                        "DOM.getBoxModel",
                        json!({ "backendNodeId": backend_id }),
                        Duration::from_millis(800),
                    )
                    .await
                {
                    if let Some(fresh_bbox) = bbox_from_box_model(&model) {
                        el.bbox = Some(fresh_bbox);
                    }
                }
            }
            let Some((cx, cy)) = el.center() else {
                return Err(CoreError::Config(format!(
                    "element `{id}` ({}) has no visible bounding box",
                    el.label()
                )));
            };
            return Ok((cx, cy, format!("\"{id}\" - {}", el.label()), el.bbox));
        }
        if let (Some(cx), Some(cy)) = (x, y) {
            return Ok((cx, cy, format!("({cx:.0}, {cy:.0})"), None));
        }
        Err(CoreError::Config(
            "provide either `ref` (e.g. 'e14') or both `x` and `y` coordinates".into(),
        ))
    }

    async fn dispatch_click(&self, x: f64, y: f64) -> Result<(), CoreError> {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.transport
                .send(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": kind,
                        "x": x,
                        "y": y,
                        "button": "left",
                        "clickCount": 1
                    }),
                    CDP_TIMEOUT,
                )
                .await?;
        }
        Ok(())
    }

    async fn dispatch_key(&self, key: &str) -> Result<(), CoreError> {
        for kind in ["keyDown", "keyUp"] {
            self.transport
                .send(
                    "Input.dispatchKeyEvent",
                    json!({ "type": kind, "key": key, "code": key }),
                    CDP_TIMEOUT,
                )
                .await?;
        }
        Ok(())
    }

    async fn refresh_snapshot(&mut self) -> Vec<ElementRef> {
        if let Ok(url_val) = self.eval_js("location.href").await {
            if let Some(u) = url_val.as_str() {
                self.current_url = u.to_string();
            }
        }
        let Ok(tree) = self
            .transport
            .send("Accessibility.getFullAXTree", json!({}), CDP_TIMEOUT)
            .await
        else {
            return self.last_refs.clone();
        };
        let mut refs = parse_ax_tree(&tree, 120);
        for el in &mut refs {
            if !el.interactive {
                continue;
            }
            if let Some(backend_id) = el.backend_dom_node_id {
                if let Ok(model) = self
                    .transport
                    .send(
                        "DOM.getBoxModel",
                        json!({ "backendNodeId": backend_id }),
                        Duration::from_millis(800),
                    )
                    .await
                {
                    el.bbox = bbox_from_box_model(&model);
                }
            }
        }
        self.last_refs = refs.clone();
        refs
    }

    /// §6.4 settle window: waits at least 300 ms and up to 500 ms for network
    /// quiescence after any mutating browser action.
    async fn settle(&self) {
        let min_wait = Instant::now() + Duration::from_millis(300);
        let max_wait = Instant::now() + Duration::from_millis(500);
        tokio::time::sleep_until(min_wait.into()).await;
        while self.telemetry.in_flight.load(Ordering::Relaxed) > 0 && Instant::now() < max_wait {
            let remain = max_wait.saturating_duration_since(Instant::now());
            let _ = tokio::time::timeout(remain, self.telemetry.quiescence_notify.notified()).await;
        }
    }

    fn format_action_telemetry(
        &self,
        action: &str,
        before_url: &str,
        mark: (usize, usize, usize),
        before_refs: &[ElementRef],
        after_refs: &[ElementRef],
    ) -> String {
        let url_line = if before_url == self.current_url {
            format!("URL: {} (unchanged)", self.current_url)
        } else {
            format!("URL: {before_url} -> {}", self.current_url)
        };

        let net_list = self
            .telemetry
            .network_events
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let new_net: Vec<String> = net_list
            .iter()
            .skip(mark.2)
            .filter(|n| n.failed || n.method != "GET" || n.status.is_some_and(|s| s >= 400))
            .take(5)
            .map(|n| {
                let status = n.status.map_or("ERR".into(), |s| s.to_string());
                let body = n
                    .snippet
                    .as_deref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                format!("{} {} -> {}{}", n.method, n.url, status, body)
            })
            .collect();
        drop(net_list);

        let err_count = self
            .telemetry
            .console_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
            .saturating_sub(mark.0);
        let warn_count = self
            .telemetry
            .console_warnings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
            .saturating_sub(mark.1);
        let delta = dom_delta(before_refs, after_refs);

        let net_summary = if new_net.is_empty() {
            "none".into()
        } else {
            new_net.join("; ")
        };
        format!(
            "Action: {action}\n{url_line}\nNetwork: {net_summary}\nConsole: {err_count} errors, {warn_count} warnings\nDOM delta: {delta}"
        )
    }

    pub async fn close(&mut self) {
        self.stop.cancel();
        let _ = self
            .transport
            .send("Page.stopScreencast", json!({}), Duration::from_secs(1))
            .await;
        if let Some(pid) = self.pid.take() {
            let _ = tokio::task::spawn_blocking(move || kill_tree_graceful(pid)).await;
        }
        drop(self.job.take());
        if let Some(mut child) = self.child.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }
        let _ = std::fs::remove_dir_all(&self.profile_dir);
    }
}

impl Drop for RustCdpDriver {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(pid) = self.pid.take() {
            kill_tree_force(pid);
        }
        drop(self.job.take());
        let _ = std::fs::remove_dir_all(&self.profile_dir);
    }
}

async fn spawn_browser_with_linux_retry(
    browser: &DiscoveredBrowser,
    profile_dir: &Path,
    proxy_url: Option<&str>,
) -> Result<(Child, Option<u32>, Option<JobGuard>, u16), CoreError> {
    match spawn_browser_once(browser, profile_dir, proxy_url, false).await {
        Ok(res) => Ok(res),
        Err(first_err) => {
            if cfg!(target_os = "linux") {
                let msg = first_err.to_string().to_ascii_lowercase();
                if msg.contains("sandbox") || msg.contains("apparmor") || msg.contains("namespace") {
                    return spawn_browser_once(browser, profile_dir, proxy_url, true).await;
                }
            }
            Err(first_err)
        }
    }
}

async fn spawn_browser_once(
    browser: &DiscoveredBrowser,
    profile_dir: &Path,
    proxy_url: Option<&str>,
    no_sandbox: bool,
) -> Result<(Child, Option<u32>, Option<JobGuard>, u16), CoreError> {
    let mut cmd = tokio::process::Command::new(&browser.path);
    if browser.is_headless_shell {
        cmd.arg("--headless");
    } else {
        cmd.arg("--headless=new");
    }
    cmd.arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-gpu-sandbox")
        .arg("--window-size=1440,900")
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if no_sandbox {
        cmd.arg("--no-sandbox");
    }
    if let Some(proxy) = proxy_url {
        cmd.arg(format!("--proxy-server={proxy}"))
            .arg("--proxy-bypass-list=<-loopback>");
    }
    #[cfg(windows)]
    cmd.creation_flags(crate::process::shell::CREATE_NO_WINDOW);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                #[cfg(target_os = "linux")]
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
    }

    let mut child = cmd.spawn().map_err(|e| {
        CoreError::Config(format!(
            "failed to launch browser {}: {e}",
            browser.path.display()
        ))
    })?;
    let pid = child.id();
    #[cfg(windows)]
    let job = pid.and_then(|id| JobGuard::attach(id, false));
    #[cfg(not(windows))]
    let job = None;

    let Some(stderr) = child.stderr.take() else {
        return Err(CoreError::Config("browser stderr pipe unavailable".into()));
    };
    let mut lines = BufReader::new(stderr).lines();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    let port = loop {
        let line = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => {
                if let Some(id) = pid { kill_tree_force(id); }
                return Err(CoreError::Config(format!(
                    "timed out waiting for browser DevTools port: {}",
                    seen.join(" | ")
                )));
            }
            next = lines.next_line() => match next {
                Ok(Some(l)) => l,
                Ok(None) | Err(_) => {
                    if let Some(id) = pid { kill_tree_force(id); }
                    return Err(CoreError::Config(format!(
                        "browser exited before publishing DevTools port: {}",
                        seen.join(" | ")
                    )));
                }
            }
        };
        if let Some(idx) = line.find("ws://127.0.0.1:") {
            let after = &line[idx + "ws://127.0.0.1:".len()..];
            if let Some(port_str) = after.split('/').next() {
                if let Ok(p) = port_str.parse::<u16>() {
                    break p;
                }
            }
        }
        if seen.len() < 10 {
            seen.push(line);
        }
    };

    // Keep draining stderr so the browser never blocks on a full pipe buffer.
    tokio::spawn(async move {
        while let Ok(Some(_)) = lines.next_line().await {}
    });

    Ok((child, pid, job, port))
}
