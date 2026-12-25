//! Wire protocol between `yaca-cred-helper.exe` and the host credential broker pipe.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredRequest {
    pub session_id: String,
    pub host: String,
    #[serde(default)]
    pub repo_path: Option<String>,
    /// `"fetch"` or `"push"`.
    pub operation: String,
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CredResponse {
    Granted {
        username: String,
        token: String,
        token_id: String,
        ttl_secs: u64,
    },
    Denied {
        reason: String,
    },
}
