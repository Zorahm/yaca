//! Centralized constants for OpenAI "Sign in with ChatGPT" (ChatGPT plan usage).
//!
//! Keeping every OAuth endpoint, scope, and protocol constant in one file makes
//! specification updates easy to review and adjust in a single place.

/// OpenAI OIDC discovery document URL.
pub const DISCOVERY_URL: &str = "https://auth.openai.com/.well-known/openid-configuration";

/// Expected OIDC issuer in production.
pub const ISSUER: &str = "https://auth.openai.com";

/// Fallback authorization endpoint when discovery is unavailable.
pub const DEFAULT_AUTHORIZE_ENDPOINT: &str = "https://auth.openai.com/api/accounts/authorize";

/// Fallback token endpoint when discovery is unavailable.
pub const DEFAULT_TOKEN_ENDPOINT: &str = "https://auth.openai.com/api/accounts/oauth/token";

/// Initial client_id sent during dynamic registration for a new account.
pub const DYNAMIC_CLIENT_ID: &str = "dynamic_agent_client";

/// Human-readable application name sent only on initial dynamic registration.
pub const AGENT_NAME_HINT: &str = "Yaca";

/// OAuth resource (RFC 8707) and audience for ChatGPT plan usage.
pub const PLAN_USAGE_RESOURCE: &str = "https://api.openai.com/v1";

/// Base URL for Responses API and model discovery under ChatGPT plan usage.
pub const PLAN_USAGE_API_BASE_URL: &str = "https://api.openai.com";

/// Space-separated scopes requested for OIDC identity and ChatGPT plan usage.
pub const SCOPES: &[&str] = &[
    "openid",
    "profile",
    "email",
    "offline_access",
    "resource.invoke",
    "chatgpt.tokens.use.direct",
];

/// Joins [`SCOPES`] into the space-separated string expected by OAuth endpoints.
pub fn scope_string() -> String {
    SCOPES.join(" ")
}

/// Callback path listened to on `127.0.0.1:<ephemeral_port>`.
pub const CALLBACK_PATH: &str = "/auth/callback";

/// Refresh access tokens this many seconds before their `exp` timestamp.
pub const REFRESH_MARGIN_SECS: u64 = 120;

/// Default timeout waiting for the user to complete sign-in in the browser.
pub const LOGIN_TIMEOUT_SECS: u64 = 300;

/// Metadata filename stored inside the Yaca config directory.
pub const METADATA_FILE: &str = "chatgpt_oauth.json";

/// Prefix for keychain secret entries holding per-profile tokens.
pub const KEYCHAIN_PREFIX: &str = "chatgpt-oauth:";

/// Provider ID for the built-in ChatGPT subscription preset (distinct from API-key `openai`).
pub const CHATGPT_SUBSCRIPTION_PROVIDER_ID: &str = "chatgpt";

/// Known OpenAI App Limit / plan-usage error codes returned on `/v1/responses` or token endpoints.
pub const ERROR_CODE_APP_LIMIT: &str = "app_limit_exceeded";
pub const ERROR_CODE_USAGE_LIMIT: &str = "usage_limit_reached";
pub const ERROR_CODE_INSUFFICIENT_QUOTA: &str = "insufficient_quota";
pub const ERROR_CODE_INVALID_GRANT: &str = "invalid_grant";
