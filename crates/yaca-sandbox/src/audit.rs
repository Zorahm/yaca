//! Host-only append-only JSONL audit log (`%LOCALAPPDATA%\Yaca\sandbox\audit\<session-id>.jsonl`).
//!
//! Written strictly by the host Yaca process. AppContainer SIDs have zero ACL
//! on the audit directory. Secret token values are never recorded.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{Result, SandboxError};
use crate::paths;

/// Maximum UTF-8 bytes stored per terminal I/O audit record preview.
const MAX_IO_PREVIEW_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    pub ts_ms: u64,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<u32>,
    #[serde(flatten)]
    pub event: AuditEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditEvent {
    SlotPrepared {
        project_root: String,
        sid: String,
        network_mode: String,
        backend: String,
    },
    SlotCleaned {
        project_root: String,
        sid: String,
    },
    ProcessSpawned {
        pid: u32,
        image_path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_line: Option<String>,
    },
    ProcessExited {
        pid: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<u32>,
        abnormal: bool,
    },
    TerminalIo {
        stream: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pid: Option<u32>,
        bytes_len: usize,
        preview: String,
    },
    NetworkRequest {
        method: String,
        host: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resolved_ip: Option<String>,
        decision: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
    },
    TokenRequest {
        host: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        repo_path: Option<String>,
        operation: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        decision: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        token_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        ttl_secs: Option<u64>,
    },
    ManifestTrust {
        manifest_hash: String,
        decision: String,
    },
    CommandEvaluated {
        command_preview: String,
        zone: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    KillSwitchTriggered {
        reason: String,
        jobs_terminated: usize,
    },
}

/// Thread-safe append-only JSONL audit writer for a single session.
pub struct AuditLog {
    session_id: String,
    path: PathBuf,
    writer: Mutex<BufWriter<File>>,
}

impl AuditLog {
    pub fn open(home: &Path, session_id: &str) -> Result<Self> {
        if !paths::is_valid_session_id(session_id) {
            return Err(SandboxError::Config(format!(
                "invalid sandbox session id: {session_id}"
            )));
        }
        let dir = paths::audit_dir(home);
        std::fs::create_dir_all(&dir)?;
        let path = paths::audit_log_path(home, session_id);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        Ok(AuditLog {
            session_id: session_id.to_string(),
            path,
            writer: Mutex::new(BufWriter::new(file)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn record(&self, slot: Option<u32>, event: AuditEvent) {
        let entry = AuditRecord {
            ts_ms: paths::now_ms(),
            session_id: self.session_id.clone(),
            slot,
            event,
        };
        let Ok(mut line) = serde_json::to_string(&entry) else {
            return;
        };
        line.push('\n');
        let mut guard = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(err) = guard
            .write_all(line.as_bytes())
            .and_then(|_| guard.flush())
        {
            tracing::warn!(%err, path = %self.path.display(), "failed to write sandbox audit record");
        }
    }

    pub fn record_io(&self, slot: Option<u32>, stream: &str, pid: Option<u32>, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let slice_len = bytes.len().min(MAX_IO_PREVIEW_BYTES);
        let mut preview = String::from_utf8_lossy(&bytes[..slice_len]).into_owned();
        if bytes.len() > MAX_IO_PREVIEW_BYTES {
            preview.push_str("...[truncated]");
        }
        self.record(
            slot,
            AuditEvent::TerminalIo {
                stream: stream.to_string(),
                pid,
                bytes_len: bytes.len(),
                preview,
            },
        );
    }
}

/// Truncates a string on a UTF-8 boundary for audit previews.
pub fn truncate_preview(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = raw[..end].to_string();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_log_appends_valid_jsonl_records() {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-audit-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let log = AuditLog::open(&dir, "sess-1").unwrap();
        log.record(
            Some(0),
            AuditEvent::ProcessSpawned {
                pid: 42,
                image_path: "cmd.exe".into(),
                command_line: Some("echo hi".into()),
            },
        );
        log.record_io(Some(0), "stdout", Some(42), b"hi\r\n");

        let content = std::fs::read_to_string(log.path()).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: AuditRecord = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(first.session_id, "sess-1");
        assert_eq!(first.slot, Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
