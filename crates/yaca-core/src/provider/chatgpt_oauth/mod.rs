//! Native OpenAI "Sign in with ChatGPT" (ChatGPT plan usage) authentication.
//!
//! Coordinates OIDC discovery, dynamic client registration, PKCE sign-in via a
//! one-shot loopback callback server, per-profile keychain storage, serialized
//! refresh for rotating refresh tokens, and session revocation on logout.

pub mod config;
pub mod flow;
pub mod store;

use std::path::Path;
use std::time::Duration;

use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;
pub use store::{ChatGptAuthStatus, ChatGptProfile};

/// Result returned when logging out a ChatGPT profile.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptLogoutResult {
    pub status: ChatGptAuthStatus,
    /// `true` when OpenAI confirmed remote refresh-token revocation (HTTP 200).
    pub remote_revoked: bool,
}

/// Process-wide async lock serializing token refreshes so rotating refresh
/// tokens cannot race across concurrent provider requests.
fn refresh_lock() -> &'static AsyncMutex<()> {
    static LOCK: std::sync::OnceLock<AsyncMutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

/// Returns the current ChatGPT authentication status without exposing secrets.
pub fn status(dir: &Path) -> Result<ChatGptAuthStatus, CoreError> {
    let mut state = store::load_state(dir)?;
    for profile in &mut state.profiles {
        profile.signed_in = store::load_tokens(&profile.id).is_some();
    }
    Ok(store::status_from_state(&state))
}

/// Switches the active ChatGPT profile.
pub fn set_active_profile(dir: &Path, profile_id: &str) -> Result<ChatGptAuthStatus, CoreError> {
    let (state, ()) = store::update_state(dir, |state| {
        if !state.profiles.iter().any(|p| p.id == profile_id) {
            return Err(CoreError::Config(format!(
                "ChatGPT profile «{profile_id}» not found"
            )));
        }
        state.active_profile_id = Some(profile_id.to_string());
        Ok(())
    })?;
    Ok(store::status_from_state(&state))
}

/// Runs the interactive OAuth 2.0 + PKCE sign-in flow in the system browser.
///
/// Pass `existing_profile_id` to reauthorize a saved registration (reusing its
/// issued `client_id` and omitting `agent_name_hint`). Pass `None` to register
/// a new account with `client_id=dynamic_agent_client` and `agent_name_hint=Yaca`.
pub async fn sign_in<F>(
    dir: &Path,
    existing_profile_id: Option<&str>,
    cancel: CancellationToken,
    open_url: F,
) -> Result<ChatGptAuthStatus, CoreError>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let host_id = store::ensure_host_id(dir)?;
    let state_before = store::load_state(dir)?;
    let existing = existing_profile_id
        .and_then(|id| state_before.profiles.iter().find(|p| p.id == id))
        .cloned();
    if existing_profile_id.is_some() && existing.is_none() {
        return Err(CoreError::Config(format!(
            "ChatGPT profile «{}» not found",
            existing_profile_id.unwrap_or_default()
        )));
    }

    let is_initial_registration = existing.is_none();
    let client_id = existing
        .as_ref()
        .map_or(config::DYNAMIC_CLIENT_ID, |p| p.client_id.as_str())
        .to_string();
    let existing_tokens = existing.as_ref().and_then(|p| store::load_tokens(&p.id));
    let id_token_hint = existing_tokens
        .as_ref()
        .and_then(|t| t.id_token.as_deref());
    let login_hint = existing.as_ref().and_then(|p| p.email.as_deref());

    let http = flow::http_client();
    let endpoints = flow::discover_endpoints(&http).await;
    let (listener, redirect_uri) = flow::bind_callback_listener().await?;

    let verifier = flow::random_token();
    let challenge = flow::pkce_challenge(&verifier);
    let oauth_state = flow::random_token();
    let nonce = flow::random_token();

    let authorize_url = flow::build_authorize_url(&flow::AuthorizeParams {
        authorize_endpoint: &endpoints.authorization_endpoint,
        client_id: &client_id,
        is_initial_registration,
        ext_agent_host_id: &host_id,
        redirect_uri: &redirect_uri,
        code_challenge: &challenge,
        state: &oauth_state,
        nonce: &nonce,
        id_token_hint,
        login_hint,
    })?;

    open_url(&authorize_url)
        .map_err(|e| CoreError::Config(format!("could not open system browser: {e}")))?;

    let callback = flow::wait_for_callback(
        listener,
        &oauth_state,
        Duration::from_secs(config::LOGIN_TIMEOUT_SECS),
        cancel,
    )
    .await?;

    let exchange_client_id = resolve_exchange_client_id(
        is_initial_registration,
        &client_id,
        callback.client_id.as_deref(),
    )?;

    let token_resp = flow::exchange_code(
        &http,
        &endpoints.token_endpoint,
        &exchange_client_id,
        &callback.code,
        &redirect_uri,
        &verifier,
    )
    .await?;

    let id_claims = token_resp
        .id_token
        .as_deref()
        .and_then(store::decode_jwt_claims);
    let access_claims = store::decode_jwt_claims(&token_resp.access_token);

    if let Some(claims) = &id_claims {
        if let Some(returned_nonce) = &claims.nonce {
            if returned_nonce != &nonce {
                return Err(CoreError::Config("OIDC nonce mismatch in ID token".into()));
            }
        }
    }

    let issued_client_id = token_resp
        .client_id
        .clone()
        .filter(|id| !id.trim().is_empty() && id != config::DYNAMIC_CLIENT_ID)
        .or_else(|| {
            access_claims
                .as_ref()
                .and_then(|c| c.client_id.clone())
                .filter(|id| !id.trim().is_empty() && id != config::DYNAMIC_CLIENT_ID)
        })
        .or_else(|| {
            id_claims
                .as_ref()
                .and_then(|c| c.client_id.clone())
                .filter(|id| !id.trim().is_empty() && id != config::DYNAMIC_CLIENT_ID)
        })
        .unwrap_or_else(|| exchange_client_id.clone());

    let profile_id = existing
        .as_ref()
        .map(|p| p.id.clone())
        .unwrap_or_else(store::new_profile_id);

    let tokens = store::ChatGptTokens {
        access_token: token_resp.access_token,
        refresh_token: token_resp
            .refresh_token
            .or_else(|| existing_tokens.and_then(|t| t.refresh_token)),
        id_token: token_resp.id_token,
    };
    store::save_tokens(&profile_id, &tokens)?;

    let now = flow::now_unix_secs();
    let expires_at = token_resp
        .expires_in
        .map(|s| now.saturating_add(s))
        .or_else(|| access_claims.as_ref().and_then(|c| c.exp));

    let profile = ChatGptProfile {
        id: profile_id.clone(),
        client_id: issued_client_id,
        issuer: id_claims
            .as_ref()
            .and_then(|c| c.iss.clone())
            .or_else(|| access_claims.as_ref().and_then(|c| c.iss.clone()))
            .or_else(|| Some(endpoints.issuer)),
        sub: id_claims
            .as_ref()
            .and_then(|c| c.sub.clone())
            .or_else(|| access_claims.as_ref().and_then(|c| c.sub.clone())),
        email: id_claims
            .as_ref()
            .and_then(|c| c.email.clone())
            .or_else(|| existing.as_ref().and_then(|p| p.email.clone())),
        name: id_claims
            .as_ref()
            .and_then(|c| c.name.clone())
            .or_else(|| existing.as_ref().and_then(|p| p.name.clone())),
        scope: token_resp
            .scope
            .or_else(|| access_claims.as_ref().and_then(|c| c.scope.clone())),
        expires_at,
        earliest_refresh_at: token_resp.earliest_refresh_at,
        signed_in: true,
    };

    let (updated, ()) = store::update_state(dir, |state| {
        match state.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(slot) => *slot = profile,
            None => state.profiles.push(profile),
        }
        state.active_profile_id = Some(profile_id);
        Ok(())
    })?;
    Ok(store::status_from_state(&updated))
}

/// Returns a valid bearer access token for the active ChatGPT profile,
/// refreshing it proactively when near expiry.
pub async fn active_bearer(dir: &Path) -> Result<String, CoreError> {
    let state = store::load_state(dir)?;
    let profile_id = state
        .active_profile_id
        .ok_or_else(|| CoreError::Config("no active ChatGPT profile; sign in first".into()))?;
    bearer_for_profile(dir, &profile_id, false).await
}

/// Forces a single serialized refresh of the active ChatGPT profile's token
/// (for example after an API call returned HTTP 401).
pub async fn active_bearer_force_refresh(dir: &Path) -> Result<String, CoreError> {
    let state = store::load_state(dir)?;
    let profile_id = state
        .active_profile_id
        .ok_or_else(|| CoreError::Config("no active ChatGPT profile; sign in first".into()))?;
    bearer_for_profile(dir, &profile_id, true).await
}

/// Marks the active profile as signed out without deleting its issued `client_id`
/// mapping, so the user can reauthorize cleanly after repeated 401 failures.
pub fn mark_active_signed_out(dir: &Path) -> Result<(), CoreError> {
    store::update_state(dir, |state| {
        if let Some(active_id) = state.active_profile_id.clone() {
            store::forget_tokens(&active_id);
            if let Some(slot) = state.profiles.iter_mut().find(|p| p.id == active_id) {
                slot.signed_in = false;
                slot.expires_at = None;
                slot.earliest_refresh_at = None;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Returns a valid bearer access token for `profile_id`.
///
/// Set `force_refresh` after receiving HTTP 401 on an API call.
pub async fn bearer_for_profile(
    dir: &Path,
    profile_id: &str,
    force_refresh: bool,
) -> Result<String, CoreError> {
    let _guard = refresh_lock().lock().await;
    let state = store::load_state(dir)?;
    let profile = state
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| CoreError::Config(format!("ChatGPT profile «{profile_id}» not found")))?;
    let tokens = store::load_tokens(profile_id)
        .ok_or_else(|| CoreError::Config("ChatGPT profile is signed out; sign in again".into()))?;

    let now = flow::now_unix_secs();
    let needs_refresh = force_refresh
        || profile
            .expires_at
            .is_some_and(|exp| now.saturating_add(config::REFRESH_MARGIN_SECS) >= exp);

    if !needs_refresh {
        return Ok(tokens.access_token);
    }

    let Some(refresh_token) = tokens.refresh_token.as_deref() else {
        return Err(CoreError::Config(
            "ChatGPT access token expired and no refresh token is stored; sign in again".into(),
        ));
    };

    let http = flow::http_client();
    let endpoints = flow::discover_endpoints(&http).await;
    let resp = flow::refresh_tokens(
        &http,
        &endpoints.token_endpoint,
        &profile.client_id,
        refresh_token,
    )
    .await?;

    let renewed = store::ChatGptTokens {
        access_token: resp.access_token.clone(),
        refresh_token: resp.refresh_token.or(tokens.refresh_token),
        id_token: resp.id_token.or(tokens.id_token),
    };
    store::save_tokens(profile_id, &renewed)?;

    let new_expires_at = resp
        .expires_in
        .map(|s| flow::now_unix_secs().saturating_add(s))
        .or_else(|| store::decode_jwt_claims(&resp.access_token).and_then(|c| c.exp));

    store::update_state(dir, |state| {
        if let Some(slot) = state.profiles.iter_mut().find(|p| p.id == profile_id) {
            slot.expires_at = new_expires_at;
            slot.earliest_refresh_at = resp.earliest_refresh_at;
            if let Some(scope) = resp.scope {
                slot.scope = Some(scope);
            }
            slot.signed_in = true;
        }
        Ok(())
    })?;

    Ok(renewed.access_token)
}

/// Logs out a ChatGPT profile: attempts remote refresh-token revocation when
/// discovery returned a revocation endpoint, clears local tokens from the
/// keychain, and keeps the profile's issued `client_id` mapping for future
/// reauthorization.
pub async fn logout(dir: &Path, profile_id: &str) -> Result<ChatGptLogoutResult, CoreError> {
    let state = store::load_state(dir)?;
    let profile = state
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| CoreError::Config(format!("ChatGPT profile «{profile_id}» not found")))?;

    let remote_revoked = if let Some(refresh_token) =
        store::load_tokens(profile_id).and_then(|t| t.refresh_token)
    {
        let http = flow::http_client();
        let endpoints = flow::discover_endpoints(&http).await;
        match endpoints.revocation_endpoint.as_deref() {
            Some(endpoint) => {
                flow::revoke_refresh_token(&http, endpoint, &profile.client_id, &refresh_token)
                    .await
            }
            None => false,
        }
    } else {
        true
    };

    store::forget_tokens(profile_id);

    let (updated, ()) = store::update_state(dir, |state| {
        if let Some(slot) = state.profiles.iter_mut().find(|p| p.id == profile_id) {
            slot.signed_in = false;
            slot.expires_at = None;
            slot.earliest_refresh_at = None;
        }
        if state.active_profile_id.as_deref() == Some(profile_id) {
            state.active_profile_id = state
                .profiles
                .iter()
                .find(|p| p.signed_in)
                .map(|p| p.id.clone());
        }
        Ok(())
    })?;

    Ok(ChatGptLogoutResult {
        status: store::status_from_state(&updated),
        remote_revoked,
    })
}

/// Resolves the `client_id` to send to the token endpoint after receiving the OAuth callback.
fn resolve_exchange_client_id(
    is_initial_registration: bool,
    requested_client_id: &str,
    callback_client_id: Option<&str>,
) -> Result<String, CoreError> {
    let callback_id = callback_client_id.map(str::trim).filter(|id| !id.is_empty());
    if is_initial_registration {
        match callback_id {
            Some(issued) if issued != config::DYNAMIC_CLIENT_ID => Ok(issued.to_string()),
            _ => Err(CoreError::Config(
                "ChatGPT callback did not return an issued client_id for dynamic registration"
                    .into(),
            )),
        }
    } else {
        if let Some(returned) = callback_id {
            if returned != requested_client_id {
                return Err(CoreError::Config(
                    "ChatGPT callback returned a different client_id than this saved profile"
                        .into(),
                ));
            }
        }
        Ok(requested_client_id.to_string())
    }
}

/// Opens a URL in the user's default system browser.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("refusing to open non-HTTP(S) URL in browser".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        // Avoid `cmd /C start`, which splits the URL on `&` query separators and
        // truncates OAuth requests (triggering `missing_required_parameter`).
        open_url_windows(url)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "windows")]
fn open_url_windows(url: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    const SW_SHOWNORMAL: i32 = 1;
    let operation: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = OsStr::new(url).encode_wide().chain(Some(0)).collect();

    // SAFETY: `operation` and `target` are NUL-terminated UTF-16 buffers that
    // outlive the call; null pointers are valid for optional Win32 arguments.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed with code {result}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;

    #[test]
    fn pkce_challenge_is_base64url_sha256() {
        let challenge = flow::pkce_challenge("test-verifier");
        assert!(!challenge.is_empty());
        assert!(!challenge.contains('='));
        assert!(!challenge.contains('+'));
        assert!(!challenge.contains('/'));
    }

    #[test]
    fn resolve_exchange_client_id_enforces_issued_id_on_initial_registration() {
        assert_eq!(
            resolve_exchange_client_id(true, config::DYNAMIC_CLIENT_ID, Some("oaiapp_123"))
                .unwrap(),
            "oaiapp_123"
        );
        assert!(resolve_exchange_client_id(true, config::DYNAMIC_CLIENT_ID, None).is_err());
        assert!(
            resolve_exchange_client_id(
                true,
                config::DYNAMIC_CLIENT_ID,
                Some(config::DYNAMIC_CLIENT_ID)
            )
            .is_err()
        );
        assert_eq!(
            resolve_exchange_client_id(false, "oaiapp_123", None).unwrap(),
            "oaiapp_123"
        );
        assert_eq!(
            resolve_exchange_client_id(false, "oaiapp_123", Some("oaiapp_123")).unwrap(),
            "oaiapp_123"
        );
        assert!(resolve_exchange_client_id(false, "oaiapp_123", Some("oaiapp_other")).is_err());
    }

    #[test]
    fn authorize_url_includes_agent_name_hint_only_on_initial_registration() {
        let redirect = format!("http://{}:0{}", "127.0.0.1", config::CALLBACK_PATH);
        let initial = flow::build_authorize_url(&flow::AuthorizeParams {
            authorize_endpoint: config::DEFAULT_AUTHORIZE_ENDPOINT,
            client_id: config::DYNAMIC_CLIENT_ID,
            is_initial_registration: true,
            ext_agent_host_id: "urn:uuid:12345678-1234-4234-8234-123456789abc",
            redirect_uri: &redirect,
            code_challenge: "challenge123",
            state: "state123",
            nonce: "nonce123",
            id_token_hint: None,
            login_hint: None,
        })
        .unwrap();
        assert!(initial.contains("client_id=dynamic_agent_client"));
        assert!(initial.contains("agent_name_hint=Yaca"));
        assert!(initial.contains("code_challenge_method=S256"));
        assert!(initial.contains("chatgpt.tokens.use.direct"));

        let reauth = flow::build_authorize_url(&flow::AuthorizeParams {
            authorize_endpoint: config::DEFAULT_AUTHORIZE_ENDPOINT,
            client_id: "issued_client_42",
            is_initial_registration: false,
            ext_agent_host_id: "urn:uuid:12345678-1234-4234-8234-123456789abc",
            redirect_uri: &redirect,
            code_challenge: "challenge456",
            state: "state456",
            nonce: "nonce456",
            id_token_hint: Some("old-id-token"),
            login_hint: Some("user@example.com"),
        })
        .unwrap();
        assert!(reauth.contains("client_id=issued_client_42"));
        assert!(!reauth.contains("agent_name_hint="));
        assert!(reauth.contains("id_token_hint=old-id-token"));
        assert!(reauth.contains("login_hint=user%40example.com"));
    }

    #[test]
    fn host_id_is_persisted_and_stable() {
        let dir = std::env::temp_dir().join(format!("yaca-chatgpt-oauth-{}", uuid::Uuid::new_v4()));
        let first = store::ensure_host_id(&dir).unwrap();
        let second = store::ensure_host_id(&dir).unwrap();
        assert!(first.starts_with("urn:uuid:"));
        assert_eq!(first, second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jwt_claims_are_decoded_from_payload_segment() {
        let payload = URL_SAFE_NO_PAD.encode(
            r#"{"sub":"user_123","iss":"https://auth.openai.com","email":"dev@example.com","name":"Dev","client_id":"dyn_99","nonce":"n1","exp":1900000000}"#,
        );
        let token = format!("hdr.{payload}.sig");
        let claims = store::decode_jwt_claims(&token).unwrap();
        assert_eq!(claims.sub.as_deref(), Some("user_123"));
        assert_eq!(claims.email.as_deref(), Some("dev@example.com"));
        assert_eq!(claims.client_id.as_deref(), Some("dyn_99"));
        assert_eq!(claims.nonce.as_deref(), Some("n1"));
        assert_eq!(claims.exp, Some(1900000000));
    }
}
