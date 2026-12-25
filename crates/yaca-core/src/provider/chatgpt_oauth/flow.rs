//! OAuth 2.0 + PKCE (`S256`) protocol mechanics for OpenAI Sign in with ChatGPT.
//!
//! Includes OIDC discovery (with caching and fallbacks), authorization URL
//! construction, one-shot `127.0.0.1` callback listener with timeout and
//! cancellation support, code exchange, token refresh, and session revocation.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::config;
use crate::error::CoreError;

const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// Discovered OpenID Connect endpoints for `auth.openai.com`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcEndpoints {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    /// Loaded from OIDC discovery (`revocation_endpoint`).
    pub revocation_endpoint: Option<String>,
}

impl Default for OidcEndpoints {
    fn default() -> Self {
        Self {
            issuer: config::ISSUER.to_string(),
            authorization_endpoint: config::DEFAULT_AUTHORIZE_ENDPOINT.to_string(),
            token_endpoint: config::DEFAULT_TOKEN_ENDPOINT.to_string(),
            revocation_endpoint: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct DiscoveryDocument {
    #[serde(default)]
    issuer: Option<String>,
    #[serde(default)]
    authorization_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint: Option<String>,
    #[serde(default)]
    revocation_endpoint: Option<String>,
}

fn discovery_cache() -> &'static Mutex<Option<OidcEndpoints>> {
    static CACHE: OnceLock<Mutex<Option<OidcEndpoints>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Generates a cryptographically random URL-safe string using OS-backed UUID v4 entropy.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Computes the PKCE `S256` challenge for a `code_verifier`.
pub fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub(crate) fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(HTTP_TIMEOUT)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Fetches and caches OpenAI OIDC metadata, falling back to [`OidcEndpoints::default`].
pub async fn discover_endpoints(client: &reqwest::Client) -> OidcEndpoints {
    if let Some(cached) = discovery_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return cached;
    }

    let fallback = OidcEndpoints::default();
    let discovered = match client.get(config::DISCOVERY_URL).send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<DiscoveryDocument>().await {
            Ok(doc) => OidcEndpoints {
                issuer: doc.issuer.unwrap_or(fallback.issuer),
                authorization_endpoint: doc
                    .authorization_endpoint
                    .unwrap_or(fallback.authorization_endpoint),
                token_endpoint: doc.token_endpoint.unwrap_or(fallback.token_endpoint),
                revocation_endpoint: doc.revocation_endpoint,
            },
            Err(_) => fallback,
        },
        _ => fallback,
    };

    *discovery_cache().lock().unwrap_or_else(|e| e.into_inner()) = Some(discovered.clone());
    discovered
}

/// Parameters for building an OpenAI authorization URL.
pub struct AuthorizeParams<'a> {
    pub authorize_endpoint: &'a str,
    pub client_id: &'a str,
    pub is_initial_registration: bool,
    pub ext_agent_host_id: &'a str,
    pub redirect_uri: &'a str,
    pub code_challenge: &'a str,
    pub state: &'a str,
    pub nonce: &'a str,
    pub id_token_hint: Option<&'a str>,
    pub login_hint: Option<&'a str>,
}

/// Constructs the authorization URL with exact query encoding.
pub fn build_authorize_url(params: &AuthorizeParams<'_>) -> Result<String, CoreError> {
    let mut url = reqwest::Url::parse(params.authorize_endpoint)
        .map_err(|e| CoreError::Config(format!("invalid authorize endpoint: {e}")))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair("client_id", params.client_id);
        if params.is_initial_registration {
            query.append_pair("agent_name_hint", config::AGENT_NAME_HINT);
        }
        query.append_pair("ext_agent_host_id", params.ext_agent_host_id);
        query.append_pair("redirect_uri", params.redirect_uri);
        query.append_pair("scope", &config::scope_string());
        query.append_pair("resource", config::PLAN_USAGE_RESOURCE);
        query.append_pair("code_challenge", params.code_challenge);
        query.append_pair("code_challenge_method", "S256");
        query.append_pair("state", params.state);
        query.append_pair("nonce", params.nonce);
        if let Some(hint) = params.id_token_hint.filter(|s| !s.trim().is_empty()) {
            query.append_pair("id_token_hint", hint);
        }
        if let Some(email) = params.login_hint.filter(|s| !s.trim().is_empty()) {
            query.append_pair("login_hint", email);
        }
    }
    Ok(url.to_string())
}

/// Binds a one-shot loopback listener on `127.0.0.1` with an ephemeral port.
pub async fn bind_callback_listener() -> Result<(TcpListener, String), CoreError> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| CoreError::Config(format!("cannot bind OAuth callback listener: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CoreError::Config(format!("cannot read callback listener port: {e}")))?
        .port();
    let mut uri = String::from("http");
    uri.push_str("://");
    uri.push_str(&Ipv4Addr::LOCALHOST.to_string());
    uri.push(':');
    uri.push_str(&port.to_string());
    uri.push_str(config::CALLBACK_PATH);
    Ok((listener, uri))
}

/// Result extracted from a valid OAuth redirect callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackResult {
    pub code: String,
    /// Issued dynamic `client_id` (e.g. `oaiapp_...`) returned on initial registration.
    pub client_id: Option<String>,
}

/// Waits for a single OAuth redirect callback, validates `state`, replies with a
/// minimalist HTML status page, and closes the listener immediately.
pub async fn wait_for_callback(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<CallbackResult, CoreError> {
    let wait_future = accept_and_handle_callback(&listener, expected_state);
    tokio::select! {
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        res = tokio::time::timeout(timeout, wait_future) => {
            match res {
                Ok(inner) => inner,
                Err(_) => Err(CoreError::Config("ChatGPT sign-in timed out".into())),
            }
        }
    }
}

async fn accept_and_handle_callback(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<CallbackResult, CoreError> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|e| CoreError::Config(format!("OAuth callback accept failed: {e}")))?;

        let mut buf = vec![0u8; 8192];
        let n = match tokio::time::timeout(CALLBACK_READ_TIMEOUT, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => continue,
        };
        let req_text = String::from_utf8_lossy(&buf[..n]);
        let first_line = req_text.lines().next().unwrap_or_default();
        let target = first_line.split_whitespace().nth(1).unwrap_or_default();

        // Ignore browser favicon/health probes and keep waiting for the real callback.
        if !target.starts_with(config::CALLBACK_PATH) {
            let _ = write_http_html(&mut stream, 404, "Not found", "Unexpected callback path.").await;
            continue;
        }

        let mut base = String::from("http");
        base.push_str("://");
        base.push_str(&Ipv4Addr::LOCALHOST.to_string());
        base.push_str(target);
        let parsed = match reqwest::Url::parse(&base) {
            Ok(u) if u.path() == config::CALLBACK_PATH => u,
            Ok(_) => {
                let _ = write_http_html(&mut stream, 404, "Not found", "Unexpected callback path.").await;
                continue;
            }
            Err(_) => {
                let _ = write_http_html(
                    &mut stream,
                    400,
                    "Sign-in error",
                    "Malformed callback URL. You can close this tab.",
                )
                .await;
                return Err(CoreError::Config("malformed OAuth callback URL".into()));
            }
        };

        let mut code: Option<String> = None;
        let mut state: Option<String> = None;
        let mut client_id: Option<String> = None;
        let mut error: Option<String> = None;
        let mut error_description: Option<String> = None;

        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "code" => code = Some(v.into_owned()),
                "state" => state = Some(v.into_owned()),
                "client_id" => client_id = Some(v.into_owned()),
                "error" => error = Some(v.into_owned()),
                "error_description" => error_description = Some(v.into_owned()),
                _ => {}
            }
        }

        if let Some(err) = error {
            let detail = error_description.unwrap_or_else(|| err.clone());
            let _ = write_http_html(
                &mut stream,
                400,
                "Sign-in failed",
                &format!("{} You can close this tab and try again in Yaca.", html_escape(&detail)),
            )
            .await;
            return Err(CoreError::Config(format!("ChatGPT sign-in failed: {detail}")));
        }

        if state.as_deref() != Some(expected_state) {
            let _ = write_http_html(
                &mut stream,
                400,
                "Sign-in failed",
                "Security state mismatch. You can close this tab and try again in Yaca.",
            )
            .await;
            return Err(CoreError::Config("OAuth state mismatch".into()));
        }

        let Some(code) = code.filter(|c| !c.is_empty()) else {
            let _ = write_http_html(
                &mut stream,
                400,
                "Sign-in failed",
                "Missing authorization code. You can close this tab and try again in Yaca.",
            )
            .await;
            return Err(CoreError::Config("missing authorization code in callback".into()));
        };

        let _ = write_http_html(
            &mut stream,
            200,
            "Signed in to Yaca",
            "ChatGPT authorization completed. You can close this tab.",
        )
        .await;
        return Ok(CallbackResult {
            code,
            client_id: client_id.filter(|id| !id.trim().is_empty()),
        });
    }
}

async fn write_http_html(
    stream: &mut tokio::net::TcpStream,
    status: u16,
    title: &str,
    message: &str,
) -> std::io::Result<()> {
    let reason = if status == 200 { "OK" } else { "Bad Request" };
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:system-ui,-apple-system,sans-serif;background:#111315;color:#eef1f3;\
         display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;}}\
         .card{{max-width:420px;padding:32px;border-radius:12px;background:#181b1f;border:1px solid #2b3138;}}\
         h1{{font-size:18px;margin:0 0 8px;}}p{{font-size:14px;color:#aeb6bf;margin:0;line-height:1.5;}}</style>\
         </head><body><div class=\"card\"><h1>{title}</h1><p>{message}</p></div></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Token response returned by OpenAI's `/api/accounts/oauth/token`.
#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub earliest_refresh_at: Option<u64>,
    #[serde(default)]
    pub client_id: Option<String>,
}

/// Exchanges an authorization code for tokens.
pub async fn exchange_code(
    client: &reqwest::Client,
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<TokenResponse, CoreError> {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("code_verifier", code_verifier),
        ("resource", config::PLAN_USAGE_RESOURCE),
    ];
    send_token_form(client, token_endpoint, &form).await
}

/// Refreshes a profile's access token using its issued `client_id` and `refresh_token`.
///
/// Omits `scope` to preserve the originally granted scopes per OpenAI specification.
pub async fn refresh_tokens(
    client: &reqwest::Client,
    token_endpoint: &str,
    issued_client_id: &str,
    refresh_token: &str,
) -> Result<TokenResponse, CoreError> {
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", issued_client_id),
        ("resource", config::PLAN_USAGE_RESOURCE),
    ];
    send_token_form(client, token_endpoint, &form).await
}

async fn send_token_form(
    client: &reqwest::Client,
    token_endpoint: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse, CoreError> {
    let resp = client
        .post(token_endpoint)
        .form(form)
        .send()
        .await
        .map_err(|e| CoreError::Config(format!("OAuth token request failed: {}", e.without_url())))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| CoreError::Config(format!("could not read OAuth token response: {e}")))?;
    if !status.is_success() {
        let message = extract_oauth_error(&text);
        return Err(CoreError::Config(format!(
            "OAuth token endpoint returned HTTP {}: {message}",
            status.as_u16()
        )));
    }
    serde_json::from_str::<TokenResponse>(&text)
        .map_err(|e| CoreError::Config(format!("invalid OAuth token response JSON: {e}")))
}

/// Attempts to revoke the renewable refresh token on logout.
///
/// Returns `true` when the server confirmed revocation (HTTP 200), or `false`
/// on transient/network failure.
pub async fn revoke_refresh_token(
    client: &reqwest::Client,
    revocation_endpoint: &str,
    issued_client_id: &str,
    refresh_token: &str,
) -> bool {
    let form = [
        ("token", refresh_token),
        ("token_type_hint", "refresh_token"),
        ("client_id", issued_client_id),
    ];
    match client.post(revocation_endpoint).form(&form).send().await {
        Ok(resp) => resp.status().is_success(),
        Err(_) => false,
    }
}

fn extract_oauth_error(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(desc) = value.get("error_description").and_then(|v| v.as_str()) {
            return desc.to_string();
        }
        if let Some(err) = value.get("error").and_then(|v| v.as_str()) {
            return err.to_string();
        }
        if let Some(msg) = value
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|v| v.as_str())
        {
            return msg.to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "no error details".to_string()
    } else {
        trimmed.chars().take(300).collect()
    }
}
