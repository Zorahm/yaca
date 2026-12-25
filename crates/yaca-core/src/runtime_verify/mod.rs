//! Yaca Verify: native runtime verification orchestrator.
//!
//! Separate from `crate::verify` (which handles post-edit `settings.verify`
//! command checks). This module coordinates the full verify-and-fix loop:
//! `.yaca/verify.toml` discovery, kernel-level `.env` auditing and egress
//! blocking, OS-native process tree supervision, native Rust CDP browser
//! automation, visual QA artifacts, loop breaking, and report generation.

pub mod cdp;
pub mod config;
pub mod egress_proxy;
pub mod process_runner;
pub mod report;
pub mod security;
pub mod settings;
pub mod types;
pub mod watchdog;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, oneshot, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;
use crate::event::{AgentEvent, EventSink};
use crate::id::RequestId;
use crate::process::shell::Shell;

use self::cdp::audit::evaluate_checks;
use self::cdp::discovery::{self, browsers_cache_dir, download_chrome_headless_shell};
use self::cdp::{BrowserOptions, RustCdpDriver};
use self::config::{parse_viewport, VerifyProjectConfig};
use self::egress_proxy::{EgressSink, LoopbackEgressProxy};
use self::process_runner::{ProcessRunner, ProcessStatus};
use self::security::{audit_env, EnvAuditResult, SecretScrubber, VerifyWorktree};
pub use self::types::*;
use self::watchdog::{normalize_error_signature, LogWatchdog};

const MAX_REPLAY_EVENTS: usize = 300;

/// Decision returned by [`VerifyOrchestrator::evaluate_round`].
#[derive(Debug, Clone)]
pub enum RoundVerdict {
    NextRound { round: u8, max_rounds: u8, feedback: String },
    RunStrictVerifier,
    Complete { status: VerifyStatus, reason: String },
}

/// Snapshot of active session metadata for `AgentEvent::VerifyStatusChanged`.
#[derive(Debug, Clone, Default)]
pub struct VerifyStatusSnapshot {
    pub active: bool,
    pub session_id: Option<String>,
    pub round: u8,
    pub max_rounds: u8,
    pub strict: bool,
}

struct ReplayState {
    header: Option<VerifyStreamEvent>,
    round: Option<VerifyStreamEvent>,
    events: VecDeque<VerifyStreamEvent>,
    latest_frame: Option<VerifyStreamEvent>,
    pending_prompt: Option<VerifyPromptRequest>,
    last_report: Option<VerifyReport>,
}

impl Default for ReplayState {
    fn default() -> Self {
        ReplayState {
            header: None,
            round: None,
            events: VecDeque::with_capacity(64),
            latest_frame: None,
            pending_prompt: None,
            last_report: None,
        }
    }
}

struct ActiveSession {
    session_id: String,
    started_at: Instant,
    round_started_at: Instant,
    round: u8,
    max_rounds: u8,
    strict: bool,
    config: VerifyProjectConfig,
    config_existed: bool,
    artifacts_dir: PathBuf,
    _worktree: Option<VerifyWorktree>,
    scrubber: Arc<SecretScrubber>,
    watchdog: Arc<Mutex<LogWatchdog>>,
    proxy: Option<LoopbackEgressProxy>,
    runner: ProcessRunner,
    browser: Option<RustCdpDriver>,
    checks: Vec<VerifyCheckItem>,
    round_failures: Vec<String>,
    artifacts: Vec<VerifyArtifact>,
    egress_blocked: Vec<String>,
    last_error_sig: Option<String>,
    browser_download_declined: bool,
    strict_verified_once: bool,
    cancel: CancellationToken,
    aborted: bool,
}

/// Session-scoped coordinator shared between the session worker, dispatcher,
/// `verify_*` tools, and Tauri IPC stream subscribers.
pub struct VerifyOrchestrator {
    project_root: PathBuf,
    shell: Shell,
    events: EventSink,
    user_settings: Mutex<VerifyUserSettings>,
    remote_db_default: Option<VerifyDbDecision>,
    stream_tx: broadcast::Sender<VerifyStreamEvent>,
    replay: Arc<Mutex<ReplayState>>,
    pending_replies: Mutex<std::collections::HashMap<RequestId, oneshot::Sender<VerifyPromptReply>>>,
    active: AsyncMutex<Option<ActiveSession>>,
    status_snapshot: Mutex<VerifyStatusSnapshot>,
}

impl VerifyOrchestrator {
    pub fn new(
        project_root: PathBuf,
        shell: Shell,
        events: EventSink,
        user_settings: VerifyUserSettings,
        remote_db_default: Option<VerifyDbDecision>,
    ) -> Self {
        let (stream_tx, _) = broadcast::channel(512);
        VerifyOrchestrator {
            project_root,
            shell,
            events,
            user_settings: Mutex::new(user_settings),
            remote_db_default,
            stream_tx,
            replay: Arc::new(Mutex::new(ReplayState::default())),
            pending_replies: Mutex::new(std::collections::HashMap::new()),
            active: AsyncMutex::new(None),
            status_snapshot: Mutex::new(VerifyStatusSnapshot::default()),
        }
    }

    pub fn update_user_settings(&self, settings: VerifyUserSettings) {
        *self.user_settings.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }

    pub fn user_settings(&self) -> VerifyUserSettings {
        self.user_settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn subscribe(&self) -> (Vec<VerifyStreamEvent>, broadcast::Receiver<VerifyStreamEvent>) {
        let rx = self.stream_tx.subscribe();
        let replay = self.replay.lock().unwrap_or_else(|e| e.into_inner());
        let mut initial = Vec::new();
        if let Some(h) = &replay.header {
            initial.push(h.clone());
        }
        if let Some(r) = &replay.round {
            initial.push(r.clone());
        }
        initial.extend(replay.events.iter().cloned());
        if let Some(frame) = &replay.latest_frame {
            initial.push(frame.clone());
        }
        if let Some(req) = &replay.pending_prompt {
            initial.push(VerifyStreamEvent::PromptRequested {
                request: req.clone(),
            });
        }
        if let Some(rep) = &replay.last_report {
            initial.push(VerifyStreamEvent::SessionFinished {
                report: rep.clone(),
            });
        }
        (initial, rx)
    }

    pub fn status_snapshot(&self) -> VerifyStatusSnapshot {
        self.status_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn pending_prompt(&self) -> Option<VerifyPromptRequest> {
        self.replay
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_prompt
            .clone()
    }

    pub fn resolve_prompt(&self, request_id: &RequestId, reply: VerifyPromptReply) -> bool {
        let sender = self
            .pending_replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id);
        if let Some(tx) = sender {
            let mut replay = self.replay.lock().unwrap_or_else(|e| e.into_inner());
            if replay.pending_prompt.as_ref().is_some_and(|r| &r.id == request_id) {
                replay.pending_prompt = None;
            }
            drop(replay);
            let _ = self.stream_tx.send(VerifyStreamEvent::PromptResolved {
                request_id: request_id.clone(),
            });
            let _ = tx.send(reply);
            true
        } else {
            false
        }
    }

    pub fn ack_frame(&self, frame_id: u64) {
        if let Ok(guard) = self.active.try_lock() {
            if let Some(session) = guard.as_ref() {
                if let Some(browser) = &session.browser {
                    browser.ack_frame(frame_id);
                }
            }
        }
    }

    /// Resolves a saved verification artifact path strictly inside
    /// `.yaca/verify-artifacts/`.
    pub fn resolve_artifact(&self, raw: &str) -> Result<PathBuf, CoreError> {
        let base = crate::project::dir(&self.project_root).join("verify-artifacts");
        let candidate = Path::new(raw);
        let full = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.project_root.join(candidate)
        };
        let canon_base = std::fs::canonicalize(&base)
            .map_err(|e| CoreError::Config(format!("verify artifacts dir unavailable: {e}")))?;
        let canon_full = std::fs::canonicalize(&full)
            .map_err(|e| CoreError::Config(format!("artifact not found: {e}")))?;
        if !canon_full.starts_with(&canon_base) || !canon_full.is_file() {
            return Err(CoreError::Config(
                "artifact path escapes .yaca/verify-artifacts".into(),
            ));
        }
        Ok(canon_full)
    }

    fn emit_fn(&self) -> EgressSink {
        let tx = self.stream_tx.clone();
        let replay = self.replay.clone();
        Arc::new(move |ev: VerifyStreamEvent| {
            {
                let mut state = replay.lock().unwrap_or_else(|e| e.into_inner());
                match &ev {
                    VerifyStreamEvent::SessionStarted { .. } => state.header = Some(ev.clone()),
                    VerifyStreamEvent::RoundChanged { .. } => state.round = Some(ev.clone()),
                    VerifyStreamEvent::ScreencastFrame { .. } => {
                        state.latest_frame = Some(ev.clone())
                    }
                    VerifyStreamEvent::PromptRequested { request } => {
                        state.pending_prompt = Some(request.clone());
                    }
                    VerifyStreamEvent::PromptResolved { request_id } => {
                        if state
                            .pending_prompt
                            .as_ref()
                            .is_some_and(|r| &r.id == request_id)
                        {
                            state.pending_prompt = None;
                        }
                    }
                    VerifyStreamEvent::SessionFinished { report } => {
                        state.last_report = Some(report.clone());
                    }
                    VerifyStreamEvent::AgentActionOverlay { .. } => {}
                    _ => {
                        if state.events.len() >= MAX_REPLAY_EVENTS {
                            state.events.pop_front();
                        }
                        state.events.push_back(ev.clone());
                    }
                }
            }
            let _ = tx.send(ev);
        })
    }

    /// Aborts any active verification session immediately (safe to call from
    /// dispatcher or shutdown hooks).
    pub fn abort_now(&self) {
        let mut pending = self
            .pending_replies
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        pending.clear();
        drop(pending);
        if let Ok(mut guard) = self.active.try_lock() {
            if let Some(session) = guard.as_mut() {
                session.aborted = true;
                session.cancel.cancel();
            }
        }
    }

    /// Phase 1 & 2: load config, audit `.env*`, prompt on remote DB URIs,
    /// optionally create Tier B worktree, and start loopback egress proxy.
    pub async fn begin_session(
        &self,
        strict_flag: bool,
        turn_cancel: &CancellationToken,
    ) -> Result<(String, VerifyProjectConfig, bool, EnvAuditResult), CoreError> {
        // Tear down any lingering previous session first.
        let _ = self.finish_and_teardown(VerifyStatus::Aborted).await;

        let (config, config_existed) = VerifyProjectConfig::load(&self.project_root)?;
        let user_cfg = self.user_settings();
        let strict = strict_flag || user_cfg.strict_mode;
        let session_id = format!(
            "ver-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..10]
        );

        // Reset replay buffers for the new session.
        *self.replay.lock().unwrap_or_else(|e| e.into_inner()) = ReplayState::default();

        let audit = audit_env(&self.project_root);
        let mut shadow_remote_dbs = true;
        if !audit.remote_dbs.is_empty() {
            let decision = match self.remote_db_default {
                Some(d) => d,
                None => {
                    let req = VerifyPromptRequest {
                        id: RequestId::new(),
                        kind: VerifyPromptKind::RemoteDbUri {
                            findings: audit.remote_dbs.clone(),
                        },
                    };
                    let reply = self.wait_prompt(req, turn_cancel).await;
                    match reply {
                        Some(VerifyPromptReply::RemoteDb { decision }) => decision,
                        _ => VerifyDbDecision::Abort,
                    }
                }
            };
            match decision {
                VerifyDbDecision::Allow => shadow_remote_dbs = false,
                VerifyDbDecision::Shadow => shadow_remote_dbs = true,
                VerifyDbDecision::Abort => {
                    return Err(CoreError::Config(
                        "verification aborted: remote database URI detected in .env".into(),
                    ));
                }
            }
        }

        let worktree = match user_cfg.env_policy {
            VerifyEnvPolicy::StrictWorktree => {
                Some(VerifyWorktree::create(&self.project_root, &session_id)?)
            }
            VerifyEnvPolicy::BlockAndShadow => None,
        };
        let work_root = worktree
            .as_ref()
            .map(|wt| wt.path().to_path_buf())
            .unwrap_or_else(|| self.project_root.clone());

        let artifacts_dir = crate::project::dir(&self.project_root)
            .join("verify-artifacts")
            .join(&session_id);
        let _ = std::fs::create_dir_all(&artifacts_dir);

        let emit = self.emit_fn();
        let proxy = if user_cfg.block_egress {
            Some(
                LoopbackEgressProxy::start(user_cfg.egress_allowlist.clone(), emit.clone())
                    .await
                    .map_err(|e| {
                        CoreError::Config(format!("failed to start egress proxy: {e}"))
                    })?,
            )
        } else {
            None
        };

        let mut env: BTreeMap<String, String> = audit.build_child_env(shadow_remote_dbs);
        if let Some(p) = &proxy {
            for (k, v) in p.env_vars() {
                env.insert(k, v);
            }
        }

        let scrubber = Arc::new(audit.scrubber.clone());
        let watchdog = Arc::new(Mutex::new(LogWatchdog::new(
            config.logs.watch,
            &config.logs.fail_on_patterns,
        )));
        let runner = ProcessRunner::new(
            work_root.clone(),
            self.shell,
            env,
            scrubber.clone(),
            watchdog.clone(),
            emit.clone(),
        );

        let max_rounds = config.verify.max_rounds;
        let now = Instant::now();
        let session = ActiveSession {
            session_id: session_id.clone(),
            started_at: now,
            round_started_at: now,
            round: 1,
            max_rounds,
            strict,
            config: config.clone(),
            config_existed,
            artifacts_dir,
            _worktree: worktree,
            scrubber,
            watchdog,
            proxy,
            runner,
            browser: None,
            checks: Vec::new(),
            round_failures: Vec::new(),
            artifacts: Vec::new(),
            egress_blocked: Vec::new(),
            last_error_sig: None,
            browser_download_declined: false,
            strict_verified_once: false,
            cancel: turn_cancel.clone(),
            aborted: false,
        };
        *self.active.lock().await = Some(session);

        *self
            .status_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = VerifyStatusSnapshot {
            active: true,
            session_id: Some(session_id.clone()),
            round: 1,
            max_rounds,
            strict,
        };
        emit(VerifyStreamEvent::SessionStarted {
            session_id: session_id.clone(),
            url: config.verify.url.clone(),
        });
        emit(VerifyStreamEvent::RoundChanged {
            round: 1,
            max_rounds,
        });

        Ok((session_id, config, config_existed, audit))
    }

    async fn wait_prompt(
        &self,
        req: VerifyPromptRequest,
        cancel: &CancellationToken,
    ) -> Option<VerifyPromptReply> {
        let (tx, rx) = oneshot::channel();
        let req_id = req.id.clone();
        self.pending_replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(req_id.clone(), tx);
        let emit = self.emit_fn();
        emit(VerifyStreamEvent::PromptRequested {
            request: req.clone(),
        });
        self.events
            .emit(AgentEvent::VerifyPromptRequested { request: req });

        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            ans = rx => ans.ok(),
        };
        self.pending_replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&req_id);
        emit(VerifyStreamEvent::PromptResolved {
            request_id: req_id.clone(),
        });
        self.events
            .emit(AgentEvent::VerifyPromptResolved { request_id: req_id });
        res
    }

    // --- Tool helper methods ---

    pub async fn process_start(
        &self,
        command: Option<&str>,
        url: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<ProcessStatus, CoreError> {
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        let cmd = command.or(s.config.verify.start.as_deref());
        let target_url = url.or(s.config.verify.url.as_deref());
        let res = s
            .runner
            .start(
                cmd,
                target_url,
                s.config.verify.healthcheck_url.as_deref(),
                s.config.verify.ready_pattern.as_deref(),
                s.config.verify.attach_if_running,
                s.config.verify.boot_timeout_sec,
                s.config.verify.before.as_deref(),
                cancel,
            )
            .await;
        if let Err(ref err) = res {
            s.round_failures.push(format!("process_start: {err}"));
        }
        res
    }

    pub async fn process_restart(
        &self,
        command: Option<&str>,
        url: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<ProcessStatus, CoreError> {
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        if let Some(browser) = s.browser.as_mut() {
            browser.capture_storage_state().await;
        }
        s.runner.stop().await;
        let cmd = command.or(s.config.verify.start.as_deref());
        let target_url = url.or(s.config.verify.url.as_deref());
        let status = s
            .runner
            .start(
                cmd,
                target_url,
                s.config.verify.healthcheck_url.as_deref(),
                s.config.verify.ready_pattern.as_deref(),
                false,
                s.config.verify.boot_timeout_sec,
                None,
                cancel,
            )
            .await;
        if let Err(ref err) = status {
            s.round_failures.push(format!("process_restart: {err}"));
        }
        status
    }

    pub async fn process_stop(&self) -> Result<(), CoreError> {
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        s.runner.stop().await;
        Ok(())
    }

    pub async fn process_status(&self) -> Result<ProcessStatus, CoreError> {
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        Ok(s.runner.status())
    }

    pub async fn process_logs(&self, tail_lines: usize) -> Result<Vec<String>, CoreError> {
        let guard = self.active.lock().await;
        let s = guard
            .as_ref()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        Ok(s.runner.tail_logs(tail_lines))
    }

    pub async fn run_exec(
        &self,
        command: &str,
        timeout_sec: u64,
        cancel: &CancellationToken,
    ) -> Result<(Option<i32>, String), CoreError> {
        let (res, label) = {
            let guard = self.active.lock().await;
            let s = guard
                .as_ref()
                .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
            let out = s.runner.run_exec(command, timeout_sec, cancel).await;
            (out, command.to_string())
        };
        let mut guard = self.active.lock().await;
        if let Some(s) = guard.as_mut() {
            match &res {
                Ok((Some(0), _)) => s.checks.push(VerifyCheckItem {
                    name: label,
                    category: "exec".into(),
                    passed: true,
                    detail: Some("exit 0".into()),
                }),
                Ok((code, output)) => {
                    let msg = format!("exit {code:?}");
                    s.checks.push(VerifyCheckItem {
                        name: label.clone(),
                        category: "exec".into(),
                        passed: false,
                        detail: Some(msg.clone()),
                    });
                    s.round_failures
                        .push(format!("exec `{label}` failed ({msg}): {}", first_line(output)));
                }
                Err(err) => {
                    s.round_failures.push(format!("exec `{label}` error: {err}"));
                }
            }
        }
        res
    }

    pub async fn record_http_result(
        &self,
        method: &str,
        url: &str,
        status: Option<u16>,
        duration_ms: u64,
        failed: bool,
    ) {
        let emit = self.emit_fn();
        emit(VerifyStreamEvent::NetworkEvent {
            method: method.into(),
            url: url.into(),
            status,
            duration_ms: Some(duration_ms),
            failed,
        });
        let mut guard = self.active.lock().await;
        if let Some(s) = guard.as_mut() {
            let ok = status.is_some_and(|c| c < 500) && !failed;
            if status.is_some_and(|c| c >= 500) || failed {
                s.round_failures.push(format!(
                    "http {method} {url} -> {}",
                    status.map_or("error".into(), |c| c.to_string())
                ));
            }
            s.checks.push(VerifyCheckItem {
                name: format!("{method} {url}"),
                category: "http".into(),
                passed: ok,
                detail: status.map(|c| format!("HTTP {c}")),
            });
        }
    }

    pub async fn record_egress_blocked(&self, host: &str, source: &str) {
        let emit = self.emit_fn();
        emit(VerifyStreamEvent::EgressBlocked {
            host: host.into(),
            source: source.into(),
            ts_ms: now_ms(),
        });
        let mut guard = self.active.lock().await;
        if let Some(s) = guard.as_mut() {
            if !s.egress_blocked.iter().any(|h| h == host) {
                s.egress_blocked.push(host.to_string());
            }
        }
    }

    pub async fn scrubber(&self) -> Arc<SecretScrubber> {
        let guard = self.active.lock().await;
        guard
            .as_ref()
            .map(|s| s.scrubber.clone())
            .unwrap_or_default()
    }

    /// Launches the browser on first use, prompting once if `chrome-headless-shell`
    /// needs to be downloaded.
    pub async fn with_browser<T>(
        &self,
        cancel: &CancellationToken,
        f: impl AsyncFnOnce(&mut RustCdpDriver, &Path, &VerifyProjectConfig, &str) -> Result<T, CoreError>,
    ) -> Result<(T, Option<VerifyArtifact>), CoreError> {
        self.ensure_browser(cancel).await?;
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        let cfg = s.config.clone();
        let artifacts_dir = s.artifacts_dir.clone();
        let session_id = s.session_id.clone();
        let browser = s
            .browser
            .as_mut()
            .ok_or_else(|| CoreError::Config("browser is unavailable".into()))?;
        let out = f(browser, &artifacts_dir, &cfg, &session_id).await?;
        Ok((out, None))
    }

    pub async fn record_artifact(&self, artifact: VerifyArtifact) {
        if let Some(s) = self.active.lock().await.as_mut() {
            s.artifacts.push(artifact);
        }
    }

    pub async fn run_browser_audit(&self, cancel: &CancellationToken) -> Result<String, CoreError> {
        self.ensure_browser(cancel).await?;
        let mut guard = self.active.lock().await;
        let s = guard
            .as_mut()
            .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
        let Some(browser) = s.browser.as_mut() else {
            return Err(CoreError::Config("browser is unavailable".into()));
        };
        let dom = browser.run_audit().await?;
        let console_errs = browser.telemetry().console_error_count();
        let net_5xx = browser.telemetry().network_5xx_count();
        let (checks, failures) = evaluate_checks(&dom, console_errs, net_5xx, &s.config.ui.fail_on);
        let summary = checks
            .iter()
            .map(|c| {
                let mark = if c.passed { "PASS" } else { "FAIL" };
                let detail = c.detail.as_deref().unwrap_or("ok");
                format!("[{mark}] {}: {detail}", c.name)
            })
            .collect::<Vec<_>>()
            .join("\n");
        s.checks.retain(|c| c.category != "ui" && c.category != "network");
        s.checks.extend(checks);
        s.round_failures.extend(failures);
        Ok(summary)
    }

    async fn ensure_browser(&self, cancel: &CancellationToken) -> Result<(), CoreError> {
        let user_cfg = self.user_settings();
        let (already_open, session_id, repo_bp, proxy_url, freeze, scrubber, declined) = {
            let guard = self.active.lock().await;
            let s = guard
                .as_ref()
                .ok_or_else(|| CoreError::Config("no active verify session".into()))?;
            (
                s.browser.is_some(),
                s.session_id.clone(),
                s.config.validated_browser_path().map(str::to_string),
                s.proxy.as_ref().map(|p| p.proxy_url()),
                s.config.ui.freeze_animations,
                s.scrubber.clone(),
                s.browser_download_declined,
            )
        };
        if already_open {
            return Ok(());
        }

        let found = match discovery::discover_browser(
            user_cfg.browser_path.as_deref(),
            repo_bp.as_deref(),
        ) {
            Some(b) => b,
            None => {
                if declined {
                    return Err(CoreError::Config(
                        "no Chromium browser found and download was declined".into(),
                    ));
                }
                let req = VerifyPromptRequest {
                    id: RequestId::new(),
                    kind: VerifyPromptKind::BrowserDownload {
                        platform: discovery::cft_platform().to_string(),
                        estimated_mb: 90,
                    },
                };
                let allow = match self.wait_prompt(req, cancel).await {
                    Some(VerifyPromptReply::BrowserDownload { allow }) => allow,
                    _ => false,
                };
                if !allow {
                    if let Some(s) = self.active.lock().await.as_mut() {
                        s.browser_download_declined = true;
                    }
                    return Err(CoreError::Config(
                        "no Chromium browser found and chrome-headless-shell download was declined"
                            .into(),
                    ));
                }
                let path = download_chrome_headless_shell(&browsers_cache_dir(), cancel).await?;
                discovery::DiscoveredBrowser {
                    path,
                    is_headless_shell: true,
                }
            }
        };

        let driver = RustCdpDriver::launch(
            &found,
            BrowserOptions {
                session_id,
                proxy_url,
                block_egress: user_cfg.block_egress,
                egress_allowlist: user_cfg.egress_allowlist,
                freeze_animations: freeze,
                scrubber,
                on_event: self.emit_fn(),
            },
        )
        .await?;

        let mut guard = self.active.lock().await;
        if let Some(s) = guard.as_mut() {
            s.browser = Some(driver);
        }
        Ok(())
    }

    /// Evaluates deterministic signals at the end of a round and decides
    /// whether to continue fixing, run the strict verifier, or finish.
    pub async fn evaluate_round(&self, strict_failed_msg: Option<String>) -> RoundVerdict {
        let mut guard = self.active.lock().await;
        let Some(s) = guard.as_mut() else {
            return RoundVerdict::Complete {
                status: VerifyStatus::Aborted,
                reason: "no active session".into(),
            };
        };
        if s.aborted || s.cancel.is_cancelled() {
            return RoundVerdict::Complete {
                status: VerifyStatus::Aborted,
                reason: "aborted by user".into(),
            };
        }

        // Run browser UI invariant audit if a browser session was opened.
        if let Some(browser) = s.browser.as_mut() {
            if let Ok(dom) = browser.run_audit().await {
                let console_errs = browser.telemetry().console_error_count();
                let net_5xx = browser.telemetry().network_5xx_count();
                let (checks, failures) =
                    evaluate_checks(&dom, console_errs, net_5xx, &s.config.ui.fail_on);
                s.checks.retain(|c| c.category != "ui" && c.category != "network");
                s.checks.extend(checks);
                s.round_failures.extend(failures);
            }
        }

        let mut errors = s.round_failures.clone();
        let watchdog_errs = s
            .watchdog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .errors()
            .to_vec();
        errors.extend(watchdog_errs);
        if let Some(msg) = strict_failed_msg {
            errors.push(format!("strict verifier: {msg}"));
        }

        if s.round_started_at.elapsed().as_secs() >= s.config.verify.round_timeout_sec {
            errors.push(format!(
                "round {} exceeded timeout of {}s",
                s.round, s.config.verify.round_timeout_sec
            ));
        }

        if errors.is_empty() {
            if s.strict && !s.strict_verified_once {
                s.strict_verified_once = true;
                return RoundVerdict::RunStrictVerifier;
            }
            return RoundVerdict::Complete {
                status: VerifyStatus::Passed,
                reason: "all deterministic checks passed".into(),
            };
        }

        // Loop breaker: two consecutive rounds failing with the same signature -> BLOCKED_ENV.
        let sig = normalize_error_signature(&errors);
        if sig.is_some() && sig == s.last_error_sig {
            return RoundVerdict::Complete {
                status: VerifyStatus::BlockedEnv,
                reason: "identical failure signature repeated across two consecutive rounds".into(),
            };
        }
        s.last_error_sig = sig;

        if s.round >= s.max_rounds {
            return RoundVerdict::Complete {
                status: VerifyStatus::Failed,
                reason: format!("deterministic checks still failing after {} round(s)", s.round),
            };
        }

        // Advance to next round, preserving browser storageState and warm server.
        s.round += 1;
        s.round_started_at = Instant::now();
        s.round_failures.clear();
        s.watchdog.lock().unwrap_or_else(|e| e.into_inner()).clear_round();
        if let Some(browser) = s.browser.as_mut() {
            browser.capture_storage_state().await;
        }
        let next_round = s.round;
        let max_rounds = s.max_rounds;
        let session_id = s.session_id.clone();
        let strict = s.strict;
        drop(guard);

        *self
            .status_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = VerifyStatusSnapshot {
            active: true,
            session_id: Some(session_id),
            round: next_round,
            max_rounds,
            strict,
        };
        let emit = self.emit_fn();
        emit(VerifyStreamEvent::RoundChanged {
            round: next_round,
            max_rounds,
        });

        let feedback = format!(
            "[Yaca Verify — Round {next_round}/{max_rounds}]\n\
             Deterministic checks failed in the previous round:\n{}\n\
             Fix the root cause(s), rebuild/restart if needed, and re-verify before concluding.",
            errors
                .iter()
                .take(15)
                .map(|e| format!("- {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        RoundVerdict::NextRound {
            round: next_round,
            max_rounds,
            feedback,
        }
    }

    pub fn active_work_url(&self) -> Option<String> {
        self.active
            .try_lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|s| s.config.verify.url.clone()))
    }

    pub fn config_existed(&self) -> bool {
        self.active
            .try_lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.config_existed))
            .unwrap_or(false)
    }

    pub async fn project_ui_config(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let guard = self.active.lock().await;
        guard
            .as_ref()
            .map(|s| {
                (
                    s.config.ui.routes.clone(),
                    s.config.ui.viewports.clone(),
                    s.config.ui.themes.clone(),
                )
            })
            .unwrap_or_default()
    }

    pub fn parse_viewports(raw: &[String]) -> Vec<(u32, u32)> {
        raw.iter().filter_map(|v| parse_viewport(v)).collect()
    }

    /// Phase 6: guaranteed teardown (after hook, process tree, browser, profile,
    /// egress proxy, Tier B worktree) and report build.
    pub async fn finish_and_teardown(&self, status: VerifyStatus) -> Option<VerifyReport> {
        let mut s = self.active.lock().await.take()?;
        let final_status = if s.aborted { VerifyStatus::Aborted } else { status };

        if let Some(after) = s.config.verify.after.as_deref().filter(|c| !c.trim().is_empty()) {
            let hook_cancel = CancellationToken::new();
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                s.runner.run_exec(after, 30, &hook_cancel),
            )
            .await;
        }

        s.runner.stop().await;

        let mut egress = s.egress_blocked;
        if let Some(proxy) = &s.proxy {
            for host in proxy.blocked_hosts() {
                if !egress.contains(&host) {
                    egress.push(host);
                }
            }
        }
        if let Some(mut browser) = s.browser.take() {
            for host in browser.blocked_hosts() {
                if !egress.contains(&host) {
                    egress.push(host);
                }
            }
            browser.close().await;
        }
        if let Some(proxy) = s.proxy.take() {
            proxy.stop();
        }
        drop(s._worktree.take());

        let watchdog_errors = s
            .watchdog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .errors()
            .to_vec();
        let duration_ms = s.started_at.elapsed().as_millis() as u64;
        let report = report::build_report(
            s.session_id,
            final_status,
            s.round,
            duration_ms,
            s.checks,
            watchdog_errors,
            egress,
            s.artifacts,
        );

        *self
            .status_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = VerifyStatusSnapshot::default();
        let emit = self.emit_fn();
        emit(VerifyStreamEvent::SessionFinished {
            report: report.clone(),
        });
        Some(report)
    }
}

fn first_line(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(160)
        .collect()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Drop for VerifyOrchestrator {
    fn drop(&mut self) {
        self.abort_now();
    }
}
