//! Persistent profile metadata and keychain-backed token storage for ChatGPT OAuth.
//!
//! Non-secret profile metadata (host ID, issued dynamic `client_id`, display
//! email/name, active profile selection) lives in `<config_dir>/chatgpt_oauth.json`.
//! Sensitive credentials (`access_token`, `refresh_token`, `id_token`) are kept
//! exclusively in the system keychain via [`crate::secrets`].

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::config;
use crate::error::CoreError;
use crate::secrets;

static STATE_LOCK: Mutex<()> = Mutex::new(());
static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

/// Non-secret metadata for a single ChatGPT account registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptProfile {
    /// Local profile identifier (UUID-based so identical emails remain isolated).
    pub id: String,
    /// Issued OAuth dynamic client ID returned by OpenAI during registration.
    pub client_id: String,
    /// OIDC issuer (`https://auth.openai.com`).
    #[serde(default)]
    pub issuer: Option<String>,
    /// OIDC subject (`sub`) claim.
    #[serde(default)]
    pub sub: Option<String>,
    /// Email extracted from `id_token` (display only; never used as account key).
    #[serde(default)]
    pub email: Option<String>,
    /// Display name extracted from `id_token`.
    #[serde(default)]
    pub name: Option<String>,
    /// Granted scopes echoed by the token endpoint.
    #[serde(default)]
    pub scope: Option<String>,
    /// Unix timestamp (seconds) when the current access token expires.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Unix timestamp (seconds) when OpenAI permits proactive refresh.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub earliest_refresh_at: Option<u64>,
    /// Whether this profile currently has tokens stored in the keychain.
    #[serde(default)]
    pub signed_in: bool,
}

/// Top-level persisted metadata in `chatgpt_oauth.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptOAuthState {
    /// Stable per-installation host ID formatted as `urn:uuid:<uuid-v4>`.
    #[serde(default)]
    pub ext_agent_host_id: Option<String>,
    /// Active profile ID used for ChatGPT plan-usage inference requests.
    #[serde(default)]
    pub active_profile_id: Option<String>,
    /// Saved account registrations on this installation.
    #[serde(default)]
    pub profiles: Vec<ChatGptProfile>,
}

/// Secret credentials stored in the system keychain per profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatGptTokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
}

/// Public status snapshot returned to Desktop (Tauri) and CLI clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptAuthStatus {
    pub active_profile_id: Option<String>,
    pub profiles: Vec<ChatGptProfile>,
}

/// Claims extracted from a JWT payload (without signature verification).
#[derive(Debug, Default, Clone)]
pub struct JwtClaims {
    pub sub: Option<String>,
    pub iss: Option<String>,
    pub email: Option<String>,
    pub name: Option<String>,
    pub client_id: Option<String>,
    pub nonce: Option<String>,
    pub scope: Option<String>,
    pub exp: Option<u64>,
}

/// Decodes the base64url payload segment of a JWT into structured claims.
pub fn decode_jwt_claims(token: &str) -> Option<JwtClaims> {
    let payload_b64 = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload_b64.trim_end_matches('='))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let str_field = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    Some(JwtClaims {
        sub: str_field("sub"),
        iss: str_field("iss"),
        email: str_field("email"),
        name: str_field("name"),
        client_id: str_field("client_id"),
        nonce: str_field("nonce"),
        scope: str_field("scope"),
        exp: value.get("exp").and_then(|v| v.as_u64()),
    })
}

fn metadata_path(dir: &Path) -> PathBuf {
    dir.join(config::METADATA_FILE)
}

fn keychain_account(profile_id: &str) -> String {
    format!("{}{profile_id}", config::KEYCHAIN_PREFIX)
}

pub fn load_state(dir: &Path) -> Result<ChatGptOAuthState, CoreError> {
    let path = metadata_path(dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ChatGptOAuthState::default());
        }
        Err(e) => return Err(CoreError::Io(e)),
    };
    serde_json::from_str(&text)
        .map_err(|e| CoreError::Config(format!("{} could not be parsed: {e}", path.display())))
}

pub fn save_state(dir: &Path, state: &ChatGptOAuthState) -> Result<(), CoreError> {
    fs::create_dir_all(dir)?;
    let path = metadata_path(dir);
    let text = serde_json::to_string_pretty(state)?;
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        "{}.{}.{seq}.tmp",
        config::METADATA_FILE,
        std::process::id()
    ));
    if let Err(e) = fs::write(&temp, text).and_then(|()| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(&temp);
        return Err(CoreError::Io(e));
    }
    Ok(())
}

/// Serializes load-modify-save updates to `chatgpt_oauth.json`.
pub fn update_state<F, T>(dir: &Path, f: F) -> Result<(ChatGptOAuthState, T), CoreError>
where
    F: FnOnce(&mut ChatGptOAuthState) -> Result<T, CoreError>,
{
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = load_state(dir)?;
    let out = f(&mut state)?;
    save_state(dir, &state)?;
    Ok((state, out))
}

/// Returns the installation's persistent `ext_agent_host_id` (`urn:uuid:<v4>`),
/// generating and saving it on first use.
pub fn ensure_host_id(dir: &Path) -> Result<String, CoreError> {
    let (_state, host_id) = update_state(dir, |state| {
        if let Some(existing) = state
            .ext_agent_host_id
            .as_deref()
            .filter(|id| id.starts_with("urn:uuid:") && id.len() > 9)
        {
            return Ok(existing.to_string());
        }
        let generated = format!("urn:uuid:{}", Uuid::new_v4());
        state.ext_agent_host_id = Some(generated.clone());
        Ok(generated)
    })?;
    Ok(host_id)
}

/// Saves tokens for `profile_id` in the system keychain.
pub fn save_tokens(profile_id: &str, tokens: &ChatGptTokens) -> Result<(), CoreError> {
    let json = serde_json::to_string(tokens)?;
    secrets::store_secret(&keychain_account(profile_id), &json)
}

/// Loads tokens for `profile_id` from the system keychain.
pub fn load_tokens(profile_id: &str) -> Option<ChatGptTokens> {
    let text = secrets::read_secret(&keychain_account(profile_id))?;
    serde_json::from_str(&text).ok()
}

/// Removes tokens for `profile_id` from the system keychain.
pub fn forget_tokens(profile_id: &str) {
    secrets::forget_secret(&keychain_account(profile_id));
}

/// Builds a fresh unique profile ID.
pub fn new_profile_id() -> String {
    Uuid::new_v4().to_string()
}

/// Projects persisted state to the UI/CLI status payload.
pub fn status_from_state(state: &ChatGptOAuthState) -> ChatGptAuthStatus {
    ChatGptAuthStatus {
        active_profile_id: state.active_profile_id.clone(),
        profiles: state.profiles.clone(),
    }
}
