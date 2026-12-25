//! Shared wire types, report schema, stream events, and security settings for
//! Yaca Verify.
//!
//! Security settings live strictly in [`VerifyUserSettings`] (persisted in the
//! user's config directory) and can never be overridden by a repository's
//! `.yaca/verify.toml`.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::id::RequestId;

/// Deterministic verdict of a verification session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerifyStatus {
    Passed,
    Failed,
    BlockedEnv,
    Aborted,
}

impl fmt::Display for VerifyStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VerifyStatus::Passed => f.write_str("PASSED"),
            VerifyStatus::Failed => f.write_str("FAILED"),
            VerifyStatus::BlockedEnv => f.write_str("BLOCKED_ENV"),
            VerifyStatus::Aborted => f.write_str("ABORTED"),
        }
    }
}

/// One deterministic or agent-recorded verification check in a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct VerifyCheckItem {
    pub name: String,
    pub category: String,
    pub passed: bool,
    pub detail: Option<String>,
}

/// Kind of visual artifact captured during verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum VerifyArtifactKind {
    Screenshot,
    Som,
    ContactSheet,
    BeforeAfterDiff,
}

/// Saved visual evidence referenced by [`VerifyReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct VerifyArtifact {
    pub id: String,
    pub kind: VerifyArtifactKind,
    pub label: String,
    pub path: String,
    pub route: Option<String>,
    pub diff_percent: Option<f32>,
}

/// Final summary emitted when a verification session finishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct VerifyReport {
    pub session_id: String,
    pub status: VerifyStatus,
    pub rounds_used: u8,
    #[ts(type = "number")]
    pub duration_ms: u64,
    pub checks: Vec<VerifyCheckItem>,
    pub watchdog_errors: Vec<String>,
    pub egress_blocked: Vec<String>,
    pub artifacts: Vec<VerifyArtifact>,
    pub pr_markdown_summary: String,
}

/// A remote database URI detected during the pre-flight `.env` audit.
/// Passwords and full connection strings are intentionally omitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDbFinding {
    pub key: String,
    pub scheme: String,
    pub host: String,
    pub file: String,
}

/// Interactive confirmation raised during verification setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VerifyPromptKind {
    RemoteDbUri {
        findings: Vec<RemoteDbFinding>,
    },
    BrowserDownload {
        platform: String,
        estimated_mb: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct VerifyPromptRequest {
    pub id: RequestId,
    pub kind: VerifyPromptKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum VerifyDbDecision {
    Allow,
    Shadow,
    Abort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VerifyPromptReply {
    RemoteDb { decision: VerifyDbDecision },
    BrowserDownload { allow: bool },
}

/// Real-time telemetry streamed to the Verify side panel over a Tauri IPC Channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VerifyStreamEvent {
    SessionStarted {
        session_id: String,
        url: Option<String>,
    },
    RoundChanged {
        round: u8,
        max_rounds: u8,
    },
    ProcessLog {
        stream: String,
        line: String,
        is_error: bool,
        #[ts(type = "number")]
        ts_ms: u64,
    },
    EgressBlocked {
        host: String,
        source: String,
        #[ts(type = "number")]
        ts_ms: u64,
    },
    ScreencastFrame {
        jpeg_base64: String,
        width: u32,
        height: u32,
        #[ts(type = "number")]
        session_frame_id: u64,
    },
    AgentActionOverlay {
        action: String,
        label: String,
        x: Option<f64>,
        y: Option<f64>,
        bbox: Option<[f64; 4]>,
    },
    NetworkEvent {
        method: String,
        url: String,
        status: Option<u16>,
        #[ts(type = "number | null")]
        duration_ms: Option<u64>,
        failed: bool,
    },
    ConsoleEvent {
        level: String,
        text: String,
    },
    PromptRequested {
        request: VerifyPromptRequest,
    },
    PromptResolved {
        request_id: RequestId,
    },
    SessionFinished {
        report: VerifyReport,
    },
}

/// How Yaca isolates the target process from sensitive `.env*` variables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum VerifyEnvPolicy {
    /// Inject shadowed placeholder values into child env (Tier A).
    #[default]
    BlockAndShadow,
    /// Run inside a detached temporary `git worktree` without gitignored `.env` files (Tier B).
    StrictWorktree,
}

/// User-level security and runtime preferences stored in `<config_dir>/verify.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct VerifyUserSettings {
    pub env_policy: VerifyEnvPolicy,
    pub block_egress: bool,
    pub egress_allowlist: Vec<String>,
    pub browser_path: Option<String>,
    pub strict_mode: bool,
}

impl Default for VerifyUserSettings {
    fn default() -> Self {
        VerifyUserSettings {
            env_policy: VerifyEnvPolicy::BlockAndShadow,
            block_egress: true,
            egress_allowlist: Vec::new(),
            browser_path: None,
            strict_mode: false,
        }
    }
}
