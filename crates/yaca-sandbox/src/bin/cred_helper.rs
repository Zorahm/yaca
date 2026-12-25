//! `yaca-cred-helper`: minimal GIT_ASKPASS / git credential helper executed
//! inside the AppContainer. Connects strictly to the host Named Pipe
//! (`YACA_CRED_PIPE`) with `SECURITY_ANONYMOUS` and never stores secrets locally.

use std::io::{BufRead, BufReader, Read, Write};

use yaca_sandbox::cred::pipe_proto::{CredRequest, CredResponse};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pipe = match std::env::var("YACA_CRED_PIPE") {
        Ok(p) if !p.is_empty() => p,
        _ => std::process::exit(1),
    };
    let session_id = std::env::var("YACA_SANDBOX_SESSION").unwrap_or_default();

    // Two invocation modes:
    // 1. `GIT_ASKPASS`: argv[1] is the prompt string (e.g. "Password for 'https://github.com': ").
    // 2. `git credential get`: stdin provides `host=...`, `path=...`, etc.
    let (host, repo_path, wants_username) = if let Some(prompt) = args.get(1) {
        if prompt == "get" {
            parse_stdin_credential()
        } else {
            let lower = prompt.to_ascii_lowercase();
            let wants_user = lower.starts_with("username");
            let host = extract_host_from_prompt(prompt).unwrap_or_default();
            (host, None, wants_user)
        }
    } else {
        parse_stdin_credential()
    };

    if wants_username {
        println!("x-access-token");
        return;
    }

    if host.is_empty() {
        std::process::exit(1);
    }

    let req = CredRequest {
        session_id,
        host: host.clone(),
        repo_path,
        operation: std::env::var("YACA_GIT_OP").unwrap_or_else(|_| "fetch".into()),
        branch: std::env::var("YACA_GIT_BRANCH").ok(),
    };

    match exchange(&pipe, &req) {
        Ok(CredResponse::Granted {
            username, token, ..
        }) => {
            if args.get(1).map(String::as_str) == Some("get") {
                println!("username={username}");
                println!("password={token}");
            } else {
                println!("{token}");
            }
        }
        Ok(CredResponse::Denied { reason }) => {
            let _ = writeln!(std::io::stderr(), "yaca-cred-helper: {reason}");
            std::process::exit(1);
        }
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "yaca-cred-helper: {err}");
            std::process::exit(1);
        }
    }
}

fn parse_stdin_credential() -> (String, Option<String>, bool) {
    let mut buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut buf);
    let mut host = String::new();
    let mut path = None;
    for line in buf.lines() {
        if let Some(v) = line.strip_prefix("host=") {
            host = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("path=") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                path = Some(trimmed.to_string());
            }
        }
    }
    (host, path, false)
}

fn extract_host_from_prompt(prompt: &str) -> Option<String> {
    let after_scheme = prompt
        .split("https://")
        .nth(1)
        .or_else(|| prompt.split("http://").nth(1))?;
    let end = after_scheme
        .find(|c: char| matches!(c, '/' | '\'' | '"' | ':' | ' '))
        .unwrap_or(after_scheme.len());
    let raw = after_scheme[..end].trim();
    let host = raw.rsplit('@').next().unwrap_or(raw);
    (!host.is_empty()).then(|| host.to_string())
}

#[cfg(windows)]
fn exchange(pipe_name: &str, req: &CredRequest) -> Result<CredResponse, String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, OPEN_EXISTING,
        SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
    };

    let wide: Vec<u16> = std::ffi::OsStr::new(pipe_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err("cannot connect to credential broker pipe".into());
    }
    let mut file = unsafe { std::fs::File::from_raw_handle(handle) };
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    file.write_all(line.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(file);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line).map_err(|e| e.to_string())?;
    serde_json::from_str(&resp_line).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn exchange(socket_path: &str, req: &CredRequest) -> Result<CredResponse, String> {
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(socket_path).map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line).map_err(|e| e.to_string())?;
    serde_json::from_str(&resp_line).map_err(|e| e.to_string())
}
