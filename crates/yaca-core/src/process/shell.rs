//! Starting a command through the platform's shell.
//!
//! Which shell it is, is a fact the model has to know before it writes the
//! command, so it is stated in the system prompt next to the project root
//! rather than left to be discovered from a failure.
//!
//! On Windows the shell is PowerShell, not `cmd.exe`. cmd is what models write
//! worst: no quoting rules worth the name, `%VAR%`, `&` for `;`, and a command
//! of any size turns into a guess. PowerShell they write as readily as sh,
//! and it is on every Windows machine. PowerShell 7 (`pwsh`) is taken when it
//! is installed — it has `&&` and `||` — and Windows PowerShell 5.1 otherwise.
//!
//! How the command reaches it is the part worth reading; see
//! [`shell_command`].

use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::mpsc;

/// No console window when the app spawns a command. Without it a black
/// rectangle flashes over the window on every call.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The human's choice of shell for commands (§10).
///
/// There is one to make only on Windows; on Unix `detect_unix_shell()` picks
/// `/bin/bash`, `/usr/bin/bash`, or `/bin/sh` regardless of this setting.
/// Spelled the way the settings file keeps it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum ShellChoice {
    /// PowerShell 7 where it is installed, Windows PowerShell where it is not.
    #[default]
    Auto,
    /// `pwsh.exe`, 7 and later: installed separately.
    Pwsh,
    /// `powershell.exe`, 5.1: ships with Windows, so it is always there.
    WindowsPowerShell,
}

/// Which PowerShell commands run through.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerShell {
    Windows,
    Core,
}

#[cfg(windows)]
impl PowerShell {
    fn exe(self) -> &'static str {
        match self {
            PowerShell::Windows => "powershell.exe",
            PowerShell::Core => "pwsh.exe",
        }
    }
}

/// Whether PowerShell 7 is on this machine, looked up once.
#[cfg(windows)]
fn pwsh_installed() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path).any(|dir| dir.join(PowerShell::Core.exe()).is_file())
    })
}

/// Which Unix shell commands run through.
///
/// Prefers `bash` when installed (matching what models and Linux tasks expect:
/// `[[`, `pipefail`, `source`, arrays, process substitution) and falls back to
/// POSIX `/bin/sh` on minimal images without bash.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixShell {
    BinBash,
    UsrBinBash,
    Sh,
}

#[cfg(unix)]
impl UnixShell {
    pub fn path(self) -> &'static str {
        match self {
            UnixShell::BinBash => "/bin/bash",
            UnixShell::UsrBinBash => "/usr/bin/bash",
            UnixShell::Sh => "/bin/sh",
        }
    }
}

#[cfg(unix)]
fn detect_unix_shell() -> UnixShell {
    static FOUND: std::sync::OnceLock<UnixShell> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        if Path::new("/bin/bash").is_file() {
            UnixShell::BinBash
        } else if Path::new("/usr/bin/bash").is_file() {
            UnixShell::UsrBinBash
        } else {
            UnixShell::Sh
        }
    })
}

#[cfg(any(unix, test))]
const PATH_MARKER: &str = "__YACA_PATH__";

#[cfg(any(unix, test))]
const POSIX_PATH_PROBE_CMD: &str = r#"printf "__YACA_PATH__%s__YACA_PATH__" "$PATH""#;

#[cfg(any(unix, test))]
const FISH_PATH_PROBE_CMD: &str = r#"printf "__YACA_PATH__%s__YACA_PATH__" (string join : -- $PATH)"#;

#[cfg(unix)]
const PATH_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Returns login-shell probe arguments for the given shell basename.
///
/// Returns `None` for non-POSIX shells such as `nu`/`nushell` where bash/fish
/// syntax must not be executed; callers fall back to `detect_unix_shell()`.
#[cfg(any(unix, test))]
fn unix_path_probe_args(shell_basename: &str) -> Option<&'static [&'static str]> {
    match shell_basename {
        "bash" | "zsh" | "sh" | "dash" | "ksh" => Some(&["-l", "-c", POSIX_PATH_PROBE_CMD]),
        "fish" => Some(&["-l", "-c", FISH_PATH_PROBE_CMD]),
        _ => None,
    }
}

/// Extracts a single-line, NUL-free `PATH` payload strictly between the
/// first pair of [`PATH_MARKER`] delimiters, discarding rc banners/noise.
#[cfg(any(unix, test))]
fn extract_marked_path(output: &str) -> Option<&str> {
    let after_start = output.split_once(PATH_MARKER)?.1;
    let inner = after_start.split_once(PATH_MARKER)?.0;
    if inner.is_empty() || inner.contains('\0') || inner.contains('\n') || inner.contains('\r') {
        return None;
    }
    Some(inner)
}

/// Merges colon-separated `PATH` strings and fallback directories in order,
/// skipping empty segments and duplicates.
#[cfg(any(unix, test))]
fn merge_unix_paths(path_groups: &[&str], extra_dirs: &[std::path::PathBuf]) -> String {
    let mut seen = std::collections::HashSet::<String>::new();
    let mut parts = Vec::<String>::new();

    for group in path_groups {
        for entry in group.split(':') {
            if !entry.is_empty() && seen.insert(entry.to_string()) {
                parts.push(entry.to_string());
            }
        }
    }

    for dir in extra_dirs {
        let entry = dir.to_string_lossy();
        if !entry.is_empty() && seen.insert(entry.to_string()) {
            parts.push(entry.into_owned());
        }
    }

    parts.join(":")
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(unix)]
fn probe_shell_path(shell_path: &Path, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::time::Instant;

    let mut child = std::process::Command::new(shell_path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    // Drain stdout on a dedicated thread so noisy rc files cannot fill the pipe
    // buffer and deadlock the polling timeout loop.
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let mut limited = stdout.take(1024 * 1024);
        let _ = limited.read_to_string(&mut buf);
        let _ = tx.send(buf);
    });

    let deadline = Instant::now() + PATH_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let output = rx.recv_timeout(std::time::Duration::from_millis(250)).ok()?;
    extract_marked_path(&output).map(str::to_string)
}

#[cfg(unix)]
fn fallback_unix_path_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        for rel in [
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".pyenv/shims",
            ".asdf/shims",
            ".local/share/mise/shims",
        ] {
            let dir = home.join(rel);
            if dir.is_dir() {
                dirs.push(dir);
            }
        }
    }
    for sys in [
        "/usr/local/bin",
        #[cfg(target_os = "macos")]
        "/opt/homebrew/bin",
        #[cfg(target_os = "macos")]
        "/opt/homebrew/sbin",
    ] {
        let dir = std::path::PathBuf::from(sys);
        if dir.is_dir() {
            dirs.push(dir);
        }
    }
    dirs
}

/// Resolves and caches the user's effective `PATH` once per process on Unix so
/// GUI launches (`.desktop`, Spotlight) still find tools from login profiles
/// and common user tool directories.
#[cfg(unix)]
fn resolve_unix_path() -> &'static str {
    static RESOLVED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RESOLVED.get_or_init(|| {
        let probed = std::env::var_os("SHELL")
            .map(std::path::PathBuf::from)
            .filter(|p| is_executable_file(p))
            .and_then(|shell_path| {
                let base = shell_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                unix_path_probe_args(base).and_then(|args| probe_shell_path(&shell_path, args))
            })
            .or_else(|| {
                let fallback = Path::new(detect_unix_shell().path());
                probe_shell_path(fallback, &["-l", "-c", POSIX_PATH_PROBE_CMD])
            });

        let current = std::env::var("PATH").unwrap_or_default();
        let mut groups = Vec::new();
        if let Some(ref p) = probed {
            groups.push(p.as_str());
        }
        groups.push(current.as_str());
        let extra = fallback_unix_path_dirs();
        merge_unix_paths(&groups, &extra)
    })
}

/// The shell a session's commands run through.
///
/// Settled when the session opens and the same until it closes: the system
/// prompt names it, and the prompt is the cached prefix of every request. A
/// shell that changed mid-session — the human flipped the setting, someone
/// installed `pwsh` — would move the prefix and strand the reasoning bound to
/// it, besides leaving the model writing for a shell it is no longer given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shell {
    #[cfg(windows)]
    powershell: PowerShell,
    #[cfg(unix)]
    unix: UnixShell,
}

impl Shell {
    #[cfg(windows)]
    pub fn resolve(choice: ShellChoice) -> Shell {
        let powershell = match choice {
            ShellChoice::WindowsPowerShell => PowerShell::Windows,
            // Asked for by name and not there: a settings file carried over
            // from another machine. The command still has to run, and the
            // prompt says which shell it got.
            ShellChoice::Auto | ShellChoice::Pwsh if pwsh_installed() => PowerShell::Core,
            ShellChoice::Auto | ShellChoice::Pwsh => PowerShell::Windows,
        };
        Shell { powershell }
    }

    #[cfg(unix)]
    pub fn resolve(_choice: ShellChoice) -> Shell {
        Shell {
            unix: detect_unix_shell(),
        }
    }

    /// How the shell is named where a human reads it (§5.7 detail, system
    /// prompt).
    pub fn name(self) -> &'static str {
        #[cfg(windows)]
        return self.powershell.exe();
        #[cfg(unix)]
        return self.unix.path();
    }

    #[cfg(windows)]
    pub fn powershell(self) -> PowerShell {
        self.powershell
    }

    #[cfg(unix)]
    pub fn unix(self) -> UnixShell {
        self.unix
    }
}

impl Default for Shell {
    fn default() -> Self {
        Shell::resolve(ShellChoice::Auto)
    }
}

/// The shells there are to choose from on this machine, besides `Auto`.
///
/// Empty where there is no choice to make, and the settings window draws no
/// row for a choice that does not exist (§0).
pub fn installed() -> Vec<ShellChoice> {
    #[cfg(windows)]
    {
        let mut found = vec![ShellChoice::WindowsPowerShell];
        if pwsh_installed() {
            found.insert(0, ShellChoice::Pwsh);
        }
        found
    }
    #[cfg(unix)]
    Vec::new()
}

/// One read of a pipe. Not one line: the kernel hands over whatever it has, and
/// batching that way keeps a noisy build from becoming one event per line.
const READ_BYTES: usize = 8 * 1024;

/// Unified exit status returned by both standard `tokio::process::Child` and
/// sandboxed backend handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildExit {
    code: Option<i32>,
}

impl ChildExit {
    pub fn code(self) -> Option<i32> {
        self.code
    }

    pub fn success(self) -> bool {
        self.code == Some(0)
    }
}

/// Process handle returned by [`spawn`] and [`spawn_in_sandbox`].
pub enum ChildHandle {
    Tokio(Box<Child>),
    Sandboxed(Box<dyn yaca_sandbox::SandboxedWait>),
}

impl ChildHandle {
    pub async fn wait(&mut self) -> std::io::Result<ChildExit> {
        match self {
            ChildHandle::Tokio(child) => {
                let status = child.wait().await?;
                Ok(ChildExit {
                    code: status.code(),
                })
            }
            ChildHandle::Sandboxed(waiter) => {
                let code = waiter
                    .wait()
                    .await
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                Ok(ChildExit { code })
            }
        }
    }
}

pub struct Spawned {
    pub child: ChildHandle,
    /// `None` only if the child ended between spawn and this call.
    pub pid: Option<u32>,
    /// stdout and stderr merged, the way a terminal shows them. Closes when
    /// both pipes reach EOF, which is the signal that the output is complete.
    pub output: mpsc::Receiver<Vec<u8>>,
    /// Windows Job Object guarding this process tree; closing on drop kills
    /// any remaining descendants immediately (no-op on non-Windows).
    pub job: Option<super::job::JobGuard>,
    /// Optional kill hook invoked when stopping a sandboxed background process.
    pub kill_hook: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

/// Spawns `command` inside the session's active [`super::sandbox::SessionSandbox`].
/// Fail-closed: never falls back to the bare host shell on error.
pub fn spawn_in_sandbox(
    sandbox: &std::sync::Arc<super::sandbox::SessionSandbox>,
    command: &str,
    cwd: &Path,
) -> std::io::Result<Spawned> {
    let proc = sandbox.spawn_command(command, cwd)?;
    let pid = proc.pid;
    let slot_index = sandbox.slot_index();
    let audit_out = sandbox.audit().clone();
    let audit_err = sandbox.audit().clone();

    // Drop stdin immediately so commands never hang waiting for interactive input.
    drop(proc.stdin);

    let (tx, output) = mpsc::channel(64);
    tokio::spawn(pump_audited(proc.stdout, tx.clone(), audit_out, slot_index, "stdout", pid));
    tokio::spawn(pump_audited(proc.stderr, tx, audit_err, slot_index, "stderr", pid));

    let sb_kill = sandbox.clone();
    let kill_hook: std::sync::Arc<dyn Fn() + Send + Sync> =
        std::sync::Arc::new(move || sb_kill.kill_active());

    Ok(Spawned {
        child: ChildHandle::Sandboxed(proc.waiter),
        pid,
        output,
        job: None,
        kill_hook: Some(kill_hook),
    })
}

pub fn spawn(shell: Shell, command: &str, cwd: &Path) -> std::io::Result<Spawned> {
    spawn_with_sandbox(shell, command, cwd, &[], None, &super::sandbox::Sandbox::disabled())
}

/// [`spawn`] with optional OS sandboxing for workspace commands.
pub fn spawn_sandboxed(
    shell: Shell,
    command: &str,
    cwd: &Path,
    sandbox: &super::sandbox::Sandbox,
) -> std::io::Result<Spawned> {
    spawn_with_sandbox(shell, command, cwd, &[], None, sandbox)
}

/// [`spawn`] with what a hook needs on top: extra environment variables, and
/// bytes written to the command's standard input.
///
/// `stdin` of `None` keeps the rule `spawn` states: no terminal, so nothing
/// waits for an answer. `Some` pipes the bytes in and closes the pipe after
/// them, so a command that reads its input to the end gets an end.
pub fn spawn_with(
    shell: Shell,
    command: &str,
    cwd: &Path,
    env: &[(&str, &str)],
    stdin: Option<Vec<u8>>,
) -> std::io::Result<Spawned> {
    spawn_with_sandbox(
        shell,
        command,
        cwd,
        env,
        stdin,
        &super::sandbox::Sandbox::disabled(),
    )
}

fn spawn_with_sandbox(
    shell: Shell,
    command: &str,
    cwd: &Path,
    env: &[(&str, &str)],
    stdin: Option<Vec<u8>>,
    sandbox: &super::sandbox::Sandbox,
) -> std::io::Result<Spawned> {
    let raw_cmd = build_command(shell, command, cwd, sandbox)?;
    let mut cmd = tokio::process::Command::from(raw_cmd);
    cmd.current_dir(cwd)
        // No terminal is attached. Anything that stops to ask a question would
        // otherwise wait for an answer that cannot arrive.
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        // Ask CLI tools for plain text by default so escape codes do not bloat
        // model context or clutter the feed. Explicit caller `env` overrides win.
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CLICOLOR", "0");
    #[cfg(unix)]
    cmd.env("PATH", resolve_unix_path());
    cmd.envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // The runtime shutting down must not leave commands behind.
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let pid = child.id();

    #[cfg(windows)]
    let job = pid.and_then(|id| super::job::JobGuard::attach(id, sandbox.enabled));
    #[cfg(not(windows))]
    let job = None;

    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // Written from a task of its own: a command that answers before it has
        // read everything would otherwise wait on us while we wait on it. A
        // write that fails because the command exited early is not an error —
        // the exit status says how it went.
        tokio::spawn(async move {
            let _ = pipe.write_all(&bytes).await;
            let _ = pipe.shutdown().await;
        });
    }

    let (tx, output) = mpsc::channel(64);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(pump(out, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(pump(err, tx));
    }

    Ok(Spawned {
        child: ChildHandle::Tokio(Box::new(child)),
        pid,
        output,
        job,
        kill_hook: None,
    })
}

fn build_command(
    shell: Shell,
    command: &str,
    cwd: &Path,
    sandbox: &super::sandbox::Sandbox,
) -> std::io::Result<std::process::Command> {
    #[cfg(target_os = "linux")]
    if sandbox.enabled {
        return super::sandbox::linux_bwrap_command(
            shell.name(),
            command,
            cwd,
            &sandbox.writable_roots,
        );
    }
    #[cfg(target_os = "macos")]
    if sandbox.enabled {
        let _ = cwd;
        return super::sandbox::macos_seatbelt_command(
            shell.name(),
            command,
            &sandbox.writable_roots,
        );
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (cwd, sandbox);
    shell_command(shell, command)
}

/// What PowerShell is started with. Ours entirely — the command is not in
/// it — so there is nothing here to quote.
///
/// * Progress bars are off: with no console they arrive as XML on stderr.
/// * No colour. PowerShell 7 paints its errors with escape sequences, and the
///   feed would show `[31;1m` where the message starts. 5.1 has no `$PSStyle`
///   and nothing to turn off.
/// * Output is UTF-8. Left alone it is the machine's OEM codepage, and the
///   feed would show mojibake for every message in Russian (§0).
/// * The command comes out of the environment and is removed from it before
///   it runs, so what it starts does not inherit its own text.
/// * It runs as a script block. That is what makes errors plain text with
///   `At line:1` counted in the command itself.
#[cfg(windows)]
const BOOT: &str = "$ProgressPreference='SilentlyContinue';\
if($PSStyle){$PSStyle.OutputRendering='PlainText'};\
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false);\
$OutputEncoding=[Console]::OutputEncoding;\
$c=$env:YACA_COMMAND;Remove-Item Env:YACA_COMMAND;\
& ([scriptblock]::Create($c))";

/// Appended to the command, on a line of its own.
///
/// PowerShell ends with 0 unless told otherwise, whatever the last program
/// returned, and a failed `cargo test` that reads as success is the feed
/// lying about what happened (§0). This makes it end the way sh does: with
/// the status of the last thing that ran. It has to sit inside the command's
/// own script — `$?` asked from outside the block is always true.
#[cfg(windows)]
const TAIL: &str = "\nif (-not $?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }\nexit 0";

/// The longest command taken. An environment variable holds 32 767
/// characters; this leaves room for [`TAIL`].
#[cfg(windows)]
const MAX_COMMAND_CHARS: usize = 30_000;

#[cfg(windows)]
const COMMAND_VAR: &str = "YACA_COMMAND";

/// The command goes through the environment, not the command line.
///
/// On the command line it would have to be quoted for two parsers in a row —
/// Windows' and PowerShell's — and every `"`, `$` and backtick in it is a
/// chance to run something other than what the human approved in §5.7. The
/// encoded form (`-EncodedCommand`) avoids the quoting and brings its own
/// trouble: errors come back as XML, with line numbers counted from our
/// preamble. An environment variable is taken literally, by both.
#[cfg(windows)]
fn shell_command(shell: Shell, command: &str) -> std::io::Result<std::process::Command> {
    use std::os::windows::process::CommandExt;

    if command.encode_utf16().count() > MAX_COMMAND_CHARS {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "command is longer than {MAX_COMMAND_CHARS} characters — write it to a .ps1 file and run it"
            ),
        ));
    }

    let mut cmd = std::process::Command::new(shell.powershell.exe());
    cmd.args([
        "-NoLogo",
        // The human's profile is theirs: it may print, prompt, or redefine
        // `cd`, and none of that was in the command they approved.
        "-NoProfile",
        "-NonInteractive",
        // The machine's policy on scripts is about scripts from elsewhere,
        // and on a stock Windows it also stops `npm` — which resolves to
        // `npm.ps1` — dead. What runs here was approved by the human (§5.7).
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        BOOT,
    ]);
    cmd.env(COMMAND_VAR, format!("{command}{TAIL}"));
    cmd.creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

#[cfg(unix)]
fn shell_command(shell: Shell, command: &str) -> std::io::Result<std::process::Command> {
    use std::os::unix::process::CommandExt;

    let mut cmd = std::process::Command::new(shell.unix.path());
    cmd.arg("-c").arg(command);
    // Its own process group, so stopping it reaches what it started (kill.rs).
    cmd.process_group(0);
    Ok(cmd)
}

async fn pump<R: AsyncRead + Unpin + Send + 'static>(mut src: R, tx: mpsc::Sender<Vec<u8>>) {
    let mut buf = vec![0u8; READ_BYTES];
    loop {
        match src.read(&mut buf).await {
            // EOF, or a pipe that broke because the child was killed.
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if tx.send(buf[..n].to_vec()).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn pump_audited<R: AsyncRead + Unpin + Send + 'static>(
    mut src: R,
    tx: mpsc::Sender<Vec<u8>>,
    audit: std::sync::Arc<yaca_sandbox::AuditLog>,
    slot_index: Option<u32>,
    stream: &'static str,
    pid: Option<u32>,
) {
    let mut buf = vec![0u8; READ_BYTES];
    loop {
        match src.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                audit.record_io(slot_index, stream, pid, &buf[..n]);
                if tx.send(buf[..n].to_vec()).await.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    /// Runs a command to the end: its exit code and everything it printed.
    async fn run(command: &str) -> (Option<i32>, String) {
        let dir = TempDir::new();
        let mut spawned = spawn(Shell::default(), command, dir.path()).unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = spawned.output.recv().await {
            bytes.extend(chunk);
        }
        let status = spawned.child.wait().await.unwrap();
        (status.code(), String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn the_command_is_taken_literally() {
        // Each of these means something to cmd, to PowerShell's own command
        // line, or to both. None of them may be read before the command is.
        let (code, out) = run(r#"Write-Output "a `"b`" $(1 + 1) %PATH% ^ & | 'c'""#).await;
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(out.trim(), r#"a "b" 2 %PATH% ^ & | 'c'"#);
    }

    #[tokio::test]
    async fn a_failing_program_fails_the_command() {
        // PowerShell itself would end with 0 here.
        let (code, _) = run("cmd /c 'exit 7'").await;
        assert_eq!(code, Some(7));
    }

    #[tokio::test]
    async fn the_exit_code_is_the_last_commands_as_in_sh() {
        let (code, out) = run("cmd /c 'exit 7'; Write-Output after").await;
        assert_eq!(code, Some(0));
        assert_eq!(out.trim(), "after");
    }

    #[tokio::test]
    async fn a_cmdlet_that_fails_last_fails_the_command() {
        let (code, out) = run("Get-Item no-such-file-here").await;
        assert_eq!(code, Some(1));
        // Plain text, whichever PowerShell it is: 5.1 would send XML if the
        // command arrived encoded, and 7 paints its errors unless told not to.
        assert!(out.contains("no-such-file-here"), "{out}");
        assert!(!out.contains("CLIXML"), "{out}");
        assert!(!out.contains('\u{1b}'), "{out:?}");
    }

    #[tokio::test]
    async fn chaining_works_the_way_the_prompt_says_it_does() {
        // The system prompt tells the model which of the two it may write.
        let chained = match Shell::default().powershell() {
            PowerShell::Core => "Write-Output a && Write-Output b",
            PowerShell::Windows => "Write-Output a; if ($?) { Write-Output b }",
        };
        let (code, out) = run(chained).await;
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(out.split_whitespace().collect::<Vec<_>>(), vec!["a", "b"]);
    }

    #[tokio::test]
    async fn an_explicit_exit_is_kept() {
        let (code, out) = run("Write-Output before; exit 3").await;
        assert_eq!(code, Some(3));
        assert_eq!(out.trim(), "before");
    }

    #[tokio::test]
    async fn unicode_comes_out_as_utf8() {
        let (_, out) = run("Write-Output 'café'").await;
        assert_eq!(out.trim(), "café");
    }

    #[tokio::test]
    async fn several_lines_are_one_script() {
        let (code, out) = run("$x = 2\n$y = 3\nWrite-Output ($x * $y)").await;
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(out.trim(), "6");
    }

    #[tokio::test]
    async fn what_the_command_starts_does_not_inherit_its_text() {
        let (_, out) = run("cmd /c 'echo [%YACA_COMMAND%]'").await;
        // cmd leaves an unset variable as written.
        assert_eq!(out.trim(), "[%YACA_COMMAND%]");
    }

    #[tokio::test]
    async fn a_command_too_long_to_carry_is_refused_before_it_starts() {
        let dir = TempDir::new();
        let long = format!("Write-Output '{}'", "x".repeat(MAX_COMMAND_CHARS));
        let err = spawn(Shell::default(), &long, dir.path())
            .err()
            .expect("should not start");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn windows_powershell_is_always_there_to_choose() {
        assert!(installed().contains(&ShellChoice::WindowsPowerShell));
        assert_eq!(
            Shell::resolve(ShellChoice::WindowsPowerShell).name(),
            "powershell.exe"
        );
    }

    #[test]
    fn a_shell_asked_for_and_missing_falls_back_to_one_that_runs() {
        // A settings file carried from a machine that had PowerShell 7.
        let got = Shell::resolve(ShellChoice::Pwsh);
        let offered = installed().contains(&ShellChoice::Pwsh);
        assert_eq!(got.name() == "pwsh.exe", offered);
        // And what is chosen automatically is the same answer.
        assert_eq!(Shell::resolve(ShellChoice::Auto), got);
    }

    #[tokio::test]
    async fn the_chosen_shell_is_the_one_that_runs() {
        let dir = TempDir::new();
        let shell = Shell::resolve(ShellChoice::WindowsPowerShell);
        let mut spawned = spawn(shell, "$PSVersionTable.PSVersion.Major", dir.path()).unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = spawned.output.recv().await {
            bytes.extend(chunk);
        }
        assert_eq!(String::from_utf8_lossy(&bytes).trim(), "5");
    }

    #[tokio::test]
    async fn color_disabling_env_vars_are_passed_to_child_processes() {
        let (code, out) = run("Write-Output \"$env:NO_COLOR|$env:FORCE_COLOR|$env:CLICOLOR\"").await;
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(out.trim(), "1|0|0");
    }
}

#[cfg(test)]
mod unix_path_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn chooses_probe_args_per_shell_basename() {
        for sh in ["bash", "zsh", "sh", "dash", "ksh"] {
            let args = unix_path_probe_args(sh).expect(sh);
            assert_eq!(args, ["-l", "-c", POSIX_PATH_PROBE_CMD]);
        }
        assert_eq!(
            unix_path_probe_args("fish"),
            Some(["-l", "-c", FISH_PATH_PROBE_CMD].as_slice())
        );
        assert_eq!(unix_path_probe_args("nu"), None);
        assert_eq!(unix_path_probe_args("nushell"), None);
        assert_eq!(unix_path_probe_args("elvish"), None);
    }

    #[test]
    fn extracts_marked_path_and_ignores_rc_noise() {
        let noisy = "fastfetch banner\nnvm warning\n__YACA_PATH__/home/u/.cargo/bin:/usr/bin__YACA_PATH__\nbye\n";
        assert_eq!(
            extract_marked_path(noisy),
            Some("/home/u/.cargo/bin:/usr/bin")
        );
        assert_eq!(extract_marked_path("no markers here"), None);
        assert_eq!(extract_marked_path("__YACA_PATH__unclosed"), None);
        assert_eq!(extract_marked_path("__YACA_PATH____YACA_PATH__"), None);
        assert_eq!(
            extract_marked_path("__YACA_PATH__/usr/bin\n/bin__YACA_PATH__"),
            None
        );
        assert_eq!(
            extract_marked_path("__YACA_PATH__/usr/bin\0/bin__YACA_PATH__"),
            None
        );
    }

    #[test]
    fn merges_and_deduplicates_paths_preserving_order() {
        let merged = merge_unix_paths(
            &[
                "/home/u/.cargo/bin::/usr/local/bin:/usr/bin",
                "/usr/bin:/home/u/.local/bin:/bin",
            ],
            &[
                PathBuf::from("/home/u/.local/bin"),
                PathBuf::from("/home/u/.bun/bin"),
            ],
        );
        assert_eq!(
            merged,
            "/home/u/.cargo/bin:/usr/local/bin:/usr/bin:/home/u/.local/bin:/bin:/home/u/.bun/bin"
        );
    }
}
