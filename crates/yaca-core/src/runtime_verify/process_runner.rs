//! Target application process runner with OS-native process tree cleanup,
//! separate `stdout`/`stderr` streaming, secret scrubbing, and Log Watchdog
//! integration.

use std::collections::{BTreeMap, VecDeque};
use std::net::TcpListener as StdTcpListener;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::net::TcpStream;
use tokio::process::Child;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;
use crate::process::job::JobGuard;
use crate::process::shell::Shell;

use super::egress_proxy::EgressSink;
use super::security::SecretScrubber;
use super::types::VerifyStreamEvent;
use super::watchdog::LogWatchdog;

const MAX_LOG_LINES: usize = 4_000;
const EXEC_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ProcessStatus {
    pub running: bool,
    pub attached_existing: bool,
    pub pid: Option<u32>,
    pub command: Option<String>,
    pub url: Option<String>,
    pub exit_code: Option<i32>,
}

struct RunningChild {
    child: Child,
    pid: Option<u32>,
    command: String,
    #[allow(dead_code)]
    job: Option<JobGuard>,
    exit_code: Arc<Mutex<Option<i32>>>,
    stop: CancellationToken,
}

pub struct ProcessRunner {
    cwd: PathBuf,
    shell: Shell,
    env: BTreeMap<String, String>,
    scrubber: Arc<SecretScrubber>,
    watchdog: Arc<Mutex<LogWatchdog>>,
    on_event: EgressSink,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_notify: Arc<Notify>,
    active: Option<RunningChild>,
    attached_existing: bool,
    active_url: Option<String>,
    last_command: Option<String>,
    last_exit_code: Option<i32>,
}

impl ProcessRunner {
    pub fn new(
        cwd: PathBuf,
        shell: Shell,
        env: BTreeMap<String, String>,
        scrubber: Arc<SecretScrubber>,
        watchdog: Arc<Mutex<LogWatchdog>>,
        on_event: EgressSink,
    ) -> Self {
        ProcessRunner {
            cwd,
            shell,
            env,
            scrubber,
            watchdog,
            on_event,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(256))),
            log_notify: Arc::new(Notify::new()),
            active: None,
            attached_existing: false,
            active_url: None,
            last_command: None,
            last_exit_code: None,
        }
    }

    pub fn set_env(&mut self, env: BTreeMap<String, String>) {
        self.env = env;
    }

    pub fn set_cwd(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
    }

    pub fn status(&mut self) -> ProcessStatus {
        self.poll_exit();
        ProcessStatus {
            running: self.active.is_some() || self.attached_existing,
            attached_existing: self.attached_existing,
            pid: self.active.as_ref().and_then(|c| c.pid),
            command: self
                .active
                .as_ref()
                .map(|c| c.command.clone())
                .or_else(|| self.last_command.clone()),
            url: self.active_url.clone(),
            exit_code: self.last_exit_code,
        }
    }

    pub fn tail_logs(&self, lines: usize) -> Vec<String> {
        let guard = self.logs.lock().unwrap_or_else(|e| e.into_inner());
        let skip = guard.len().saturating_sub(lines.max(1));
        guard.iter().skip(skip).cloned().collect()
    }

    /// Starts the target process (or attaches to an already listening port when
    /// `attach_if_running` is true) and waits for readiness.
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        &mut self,
        command: Option<&str>,
        url: Option<&str>,
        healthcheck_url: Option<&str>,
        ready_pattern: Option<&str>,
        attach_if_running: bool,
        boot_timeout_sec: u64,
        before_hook: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<ProcessStatus, CoreError> {
        self.poll_exit();
        if self.active.is_some() || self.attached_existing {
            return Ok(self.status());
        }

        // Resolve URL (allocating an ephemeral loopback port when port is 0 or absent).
        let (resolved_url, allocated_port) = resolve_target_url(url)?;
        if attach_if_running {
            if let Some(ref target) = resolved_url {
                if is_port_listening(target).await {
                    self.attached_existing = true;
                    self.active_url = Some(target.clone());
                    return Ok(self.status());
                }
            }
        }

        let cmd_str = command
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::Config(
                    "no start command configured; set `[verify].start` in .yaca/verify.toml or pass `command`"
                        .into(),
                )
            })?
            .to_string();

        if let Some(hook) = before_hook.map(str::trim).filter(|s| !s.is_empty()) {
            let (code, output) = self.run_exec(hook, boot_timeout_sec.min(120), cancel).await?;
            if code != Some(0) {
                return Err(CoreError::Config(format!(
                    "before hook failed (exit {code:?}): {output}"
                )));
            }
        }

        let mut env = self.env.clone();
        if let Some(port) = allocated_port {
            env.insert("PORT".into(), port.to_string());
        }

        let mut child = spawn_shell_separate_pipes(self.shell, &cmd_str, &self.cwd, &env)?;
        let pid = child.id();
        let job = attach_job_guard(pid);
        let stop = CancellationToken::new();
        let exit_code = Arc::new(Mutex::new(None));

        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(pump_lines(
                stdout,
                "stdout",
                self.scrubber.clone(),
                self.watchdog.clone(),
                self.logs.clone(),
                self.log_notify.clone(),
                self.on_event.clone(),
                stop.clone(),
            ));
        }
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(pump_lines(
                stderr,
                "stderr",
                self.scrubber.clone(),
                self.watchdog.clone(),
                self.logs.clone(),
                self.log_notify.clone(),
                self.on_event.clone(),
                stop.clone(),
            ));
        }

        self.last_command = Some(cmd_str.clone());
        self.last_exit_code = None;
        self.active_url = resolved_url.clone();
        self.active = Some(RunningChild {
            child,
            pid,
            command: cmd_str,
            job,
            exit_code,
            stop,
        });

        let check_url = healthcheck_url
            .map(str::to_string)
            .or_else(|| resolved_url.clone());
        let ready_res = self
            .wait_ready(
                ready_pattern,
                check_url.as_deref(),
                Duration::from_secs(boot_timeout_sec.max(1)),
                cancel,
            )
            .await;

        if let Err(err) = ready_res {
            self.stop().await;
            return Err(err);
        }

        Ok(self.status())
    }

    async fn wait_ready(
        &mut self,
        ready_pattern: Option<&str>,
        healthcheck_url: Option<&str>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let ready_re = ready_pattern
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|p| {
                Regex::new(p)
                    .or_else(|_| Regex::new(&regex::escape(p)))
                    .expect("escaped regex is valid")
            });

        if ready_re.is_none() && healthcheck_url.is_none() {
            // Brief settle window to catch immediate startup crashes.
            tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
            self.poll_exit();
            if self.active.is_none() && self.last_exit_code.unwrap_or(1) != 0 {
                return Err(CoreError::Config(format!(
                    "process exited immediately with code {:?}",
                    self.last_exit_code
                )));
            }
            return Ok(());
        }

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| CoreError::Config(e.to_string()))?;

        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            self.poll_exit();
            if self.active.is_none() {
                let tail = self.tail_logs(20).join("\n");
                return Err(CoreError::Config(format!(
                    "process exited before becoming ready (code {:?}):\n{tail}",
                    self.last_exit_code
                )));
            }

            if let Some(re) = &ready_re {
                let matched = self
                    .logs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .any(|line| re.is_match(line));
                if matched {
                    return Ok(());
                }
            }
            if let Some(url) = healthcheck_url {
                if let Ok(resp) = client.get(url).send().await {
                    if resp.status().is_success() {
                        return Ok(());
                    }
                }
            }
            if Instant::now() >= deadline {
                let tail = self.tail_logs(20).join("\n");
                return Err(CoreError::Config(format!(
                    "timed out waiting for readiness after {}s:\n{tail}",
                    timeout.as_secs()
                )));
            }
            tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                _ = self.log_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }
    }

    /// Runs a bounded one-shot command inside the same sanitized environment,
    /// egress proxy, working directory, and OS-native process tree guard.
    pub async fn run_exec(
        &self,
        command: &str,
        timeout_sec: u64,
        cancel: &CancellationToken,
    ) -> Result<(Option<i32>, String), CoreError> {
        let mut child = spawn_shell_separate_pipes(self.shell, command, &self.cwd, &self.env)?;
        let pid = child.id();
        let _job = attach_job_guard(pid);
        let stop = CancellationToken::new();
        let captured = Arc::new(Mutex::new(String::new()));

        let out_task = child.stdout.take().map(|r| {
            tokio::spawn(pump_exec_lines(
                r,
                "stdout",
                self.scrubber.clone(),
                self.watchdog.clone(),
                captured.clone(),
                self.on_event.clone(),
                stop.clone(),
            ))
        });
        let err_task = child.stderr.take().map(|r| {
            tokio::spawn(pump_exec_lines(
                r,
                "stderr",
                self.scrubber.clone(),
                self.watchdog.clone(),
                captured.clone(),
                self.on_event.clone(),
                stop.clone(),
            ))
        });

        let limit = Duration::from_secs(timeout_sec.clamp(1, 300));
        let wait_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(CoreError::Cancelled),
            _ = tokio::time::sleep(limit) => {
                Err(CoreError::Config(format!("verify_exec timed out after {}s", limit.as_secs())))
            }
            status = child.wait() => status.map(Some).map_err(|e| CoreError::Config(e.to_string())),
        };

        if wait_res.is_err() {
            stop.cancel();
            if let Some(pid) = pid {
                let _ = tokio::task::spawn_blocking(move || kill_tree_graceful(pid)).await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
        }
        if let Some(t) = out_task {
            let _ = tokio::time::timeout(Duration::from_secs(2), t).await;
        }
        if let Some(t) = err_task {
            let _ = tokio::time::timeout(Duration::from_secs(2), t).await;
        }

        let output = captured
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim_end()
            .to_string();

        match wait_res {
            Ok(Some(status)) => Ok((status.code(), output)),
            Ok(None) => Ok((None, output)),
            Err(err) => Err(err),
        }
    }

    pub async fn stop(&mut self) {
        self.attached_existing = false;
        let Some(mut running) = self.active.take() else {
            return;
        };
        running.stop.cancel();
        if let Some(pid) = running.pid {
            let _ = tokio::task::spawn_blocking(move || kill_tree_graceful(pid)).await;
        }
        drop(running.job);
        if let Ok(Ok(status)) =
            tokio::time::timeout(Duration::from_secs(3), running.child.wait()).await
        {
            self.last_exit_code = status.code();
            *running.exit_code.lock().unwrap_or_else(|e| e.into_inner()) = status.code();
        }
    }

    fn poll_exit(&mut self) {
        let exited = match &mut self.active {
            Some(running) => running.child.try_wait().ok().flatten(),
            None => return,
        };
        if let Some(status) = exited {
            if let Some(running) = self.active.take() {
                running.stop.cancel();
                self.last_exit_code = status.code();
                *running.exit_code.lock().unwrap_or_else(|e| e.into_inner()) = status.code();
            }
        }
    }
}

impl Drop for ProcessRunner {
    fn drop(&mut self) {
        if let Some(running) = self.active.take() {
            running.stop.cancel();
            if let Some(pid) = running.pid {
                kill_tree_force(pid);
            }
            drop(running.job);
        }
    }
}

fn attach_job_guard(pid: Option<u32>) -> Option<JobGuard> {
    #[cfg(windows)]
    {
        pid.and_then(|id| JobGuard::attach(id, false))
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// Terminates a process tree cleanly: on Unix sends `SIGTERM`, waits up to 2 s,
/// then `SIGKILL`; on Windows terminates via `taskkill /T /F` (plus Job Object drop).
pub fn kill_tree_graceful(pid: u32) {
    #[cfg(unix)]
    {
        let Ok(group) = i32::try_from(pid) else {
            return;
        };
        // SAFETY: `kill` sends a signal to our own child process group.
        unsafe {
            libc::kill(-group, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            // SAFETY: signal 0 checks if the process group is still alive.
            let alive = unsafe { libc::kill(-group, 0) } == 0;
            if !alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: escalate to SIGKILL after grace period.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        crate::process::kill::tree(pid);
    }
}

pub fn kill_tree_force(pid: u32) {
    crate::process::kill::tree(pid);
}

fn spawn_shell_separate_pipes(
    shell: Shell,
    command: &str,
    cwd: &PathBuf,
    env: &BTreeMap<String, String>,
) -> Result<Child, CoreError> {
    let mut cmd = build_shell_command(shell, command)?;
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CLICOLOR", "0")
        .kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.spawn()
        .map_err(|e| CoreError::Config(format!("failed to spawn process `{command}`: {e}")))
}

#[cfg(windows)]
fn build_shell_command(shell: Shell, command: &str) -> Result<tokio::process::Command, CoreError> {
    use std::os::windows::process::CommandExt;

    let boot = "$ProgressPreference='SilentlyContinue';\
if($PSStyle){$PSStyle.OutputRendering='PlainText'};\
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false);\
$OutputEncoding=[Console]::OutputEncoding;\
$c=$env:YACA_COMMAND;Remove-Item Env:YACA_COMMAND;\
& ([scriptblock]::Create($c))";
    let tail = "\nif (-not $?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }\nexit 0";

    let mut raw = std::process::Command::new(shell.name());
    raw.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        boot,
    ]);
    raw.env("YACA_COMMAND", format!("{command}{tail}"));
    raw.creation_flags(crate::process::shell::CREATE_NO_WINDOW);
    Ok(tokio::process::Command::from(raw))
}

#[cfg(unix)]
fn build_shell_command(shell: Shell, command: &str) -> Result<tokio::process::Command, CoreError> {
    use std::os::unix::process::CommandExt;

    let mut raw = std::process::Command::new(shell.name());
    raw.arg("-c").arg(command);
    raw.process_group(0);
    #[cfg(target_os = "linux")]
    // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGKILL)` is async-signal-safe and ensures
    // child teardown if the parent crashes unexpectedly.
    unsafe {
        raw.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    Ok(tokio::process::Command::from(raw))
}

fn resolve_target_url(url: Option<&str>) -> Result<(Option<String>, Option<u16>), CoreError> {
    let Some(raw) = url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((None, None));
    };
    if let Some(replaced) = raw.strip_suffix(":0") {
        let port = allocate_free_port()?;
        return Ok((Some(format!("{replaced}:{port}")), Some(port)));
    }
    if raw.contains(":0/") {
        let port = allocate_free_port()?;
        return Ok((Some(raw.replacen(":0/", &format!(":{port}/"), 1)), Some(port)));
    }
    Ok((Some(raw.to_string()), None))
}

fn allocate_free_port() -> Result<u16, CoreError> {
    let listener = StdTcpListener::bind("127.0.0.1:0")
        .map_err(|e| CoreError::Config(format!("failed to allocate free port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CoreError::Config(format!("failed to read allocated port: {e}")))?
        .port();
    Ok(port)
}

async fn is_port_listening(url: &str) -> bool {
    let Some(host_port) = url
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest))
    else {
        return false;
    };
    let port: u16 = host_port
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(if url.starts_with("https://") { 443 } else { 80 });
    let host = super::security::extract_host(host_port);
    tokio::time::timeout(
        Duration::from_millis(250),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    .is_ok_and(|res| res.is_ok())
}

#[allow(clippy::too_many_arguments)]
async fn pump_lines<R: AsyncRead + Unpin + Send + 'static>(
    reader: R,
    stream: &'static str,
    scrubber: Arc<SecretScrubber>,
    watchdog: Arc<Mutex<LogWatchdog>>,
    logs: Arc<Mutex<VecDeque<String>>>,
    notify: Arc<Notify>,
    on_event: EgressSink,
    stop: CancellationToken,
) {
    let mut lines = BufReader::new(reader).lines();
    loop {
        let line = tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            next = lines.next_line() => match next {
                Ok(Some(line)) => line,
                Ok(None) | Err(_) => break,
            },
        };
        let clean = scrubber.scrub(&line);
        let is_error = watchdog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .observe_line(stream, &clean);
        {
            let mut buf = logs.lock().unwrap_or_else(|e| e.into_inner());
            if buf.len() >= MAX_LOG_LINES {
                buf.pop_front();
            }
            buf.push_back(format!("[{stream}] {clean}"));
        }
        on_event(VerifyStreamEvent::ProcessLog {
            stream: stream.into(),
            line: clean,
            is_error,
            ts_ms: now_ms(),
        });
        notify.notify_waiters();
    }
}

async fn pump_exec_lines<R: AsyncRead + Unpin + Send + 'static>(
    reader: R,
    stream: &'static str,
    scrubber: Arc<SecretScrubber>,
    watchdog: Arc<Mutex<LogWatchdog>>,
    captured: Arc<Mutex<String>>,
    on_event: EgressSink,
    stop: CancellationToken,
) {
    let mut lines = BufReader::new(reader).lines();
    loop {
        let line = tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            next = lines.next_line() => match next {
                Ok(Some(line)) => line,
                Ok(None) | Err(_) => break,
            },
        };
        let clean = scrubber.scrub(&line);
        let is_error = watchdog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .observe_line(stream, &clean);
        {
            let mut cap = captured.lock().unwrap_or_else(|e| e.into_inner());
            if cap.len() < EXEC_MAX_BYTES {
                if !cap.is_empty() {
                    cap.push('\n');
                }
                cap.push_str(&clean);
            }
        }
        on_event(VerifyStreamEvent::ProcessLog {
            stream: stream.into(),
            line: clean,
            is_error,
            ts_ms: now_ms(),
        });
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[tokio::test]
    async fn runs_exec_scrubs_secrets_and_triggers_watchdog() {
        let dir = TempDir::new();
        let events = Arc::new(Mutex::new(Vec::<VerifyStreamEvent>::new()));
        let sink_events = events.clone();
        let scrubber = Arc::new(SecretScrubber::new(["sk_live_topsecret99".into()]));
        let watchdog = Arc::new(Mutex::new(LogWatchdog::new(true, &["FATAL".into()])));
        let runner = ProcessRunner::new(
            dir.path().to_path_buf(),
            Shell::default(),
            BTreeMap::new(),
            scrubber,
            watchdog.clone(),
            Arc::new(move |ev| sink_events.lock().unwrap().push(ev)),
        );

        let cmd = if cfg!(windows) {
            "Write-Output 'ok sk_live_topsecret99'; Write-Error 'FATAL boom'"
        } else {
            "echo 'ok sk_live_topsecret99'; echo 'FATAL boom' >&2"
        };
        let (code, output) = runner.run_exec(cmd, 30, &CancellationToken::new()).await.unwrap();
        assert!(code.is_some());
        assert!(!output.contains("sk_live_topsecret99"));
        assert!(output.contains("[REDACTED]"));
        assert!(!watchdog.lock().unwrap().errors().is_empty());
    }

    #[tokio::test]
    async fn attaches_when_port_is_already_listening() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}");
        let dir = TempDir::new();
        let mut runner = ProcessRunner::new(
            dir.path().to_path_buf(),
            Shell::default(),
            BTreeMap::new(),
            Arc::new(SecretScrubber::default()),
            Arc::new(Mutex::new(LogWatchdog::new(false, &[]))),
            Arc::new(|_| {}),
        );

        let status = runner
            .start(None, Some(&url), None, None, true, 5, None, &CancellationToken::new())
            .await
            .unwrap();
        assert!(status.running);
        assert!(status.attached_existing);
        assert_eq!(status.url.as_deref(), Some(url.as_str()));
    }
}
