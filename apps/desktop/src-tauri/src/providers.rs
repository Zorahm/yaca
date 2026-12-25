//! Providers and their keys (§10), and the models the bottom row offers (§7.1).

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use yaca_core::provider::models;
use yaca_core::provider::registry::{ProviderSpec, Providers};
use yaca_core::secrets::{self, KeySource};
use yaca_core::usage::ModelInfo;

use crate::config_dir;

/// Channel "the provider list has changed".
///
/// They are edited in the settings window (§10), and the model switcher (§7.1)
/// shows them in the main window. Without this channel the list there would stay
/// as it was until a restart — that is, the window would lie about the state (§0).
pub const PROVIDERS_CHANNEL: &str = "yaca://providers";

/// Tells the windows that the list has changed. A failed broadcast does not fail the write:
/// the disk already holds the truth, and a missed event is a stale list, not a
/// lost setting.
pub(crate) fn announce(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit(PROVIDERS_CHANNEL, ());
}

/// The list after a command that also asked a provider for its models.
///
/// The two are answered separately because they fail separately: a key that is
/// in the keychain and a provider that is in the file stay there when the
/// address then refuses, and reporting the refusal as the command's failure
/// would say the key was not stored.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    providers: Providers,
    /// Why the provider did not answer, when it was asked and did not.
    poll_error: Option<String>,
}

fn endpoint_origin(raw: &str) -> Option<(String, String, u16)> {
    let url = tauri::Url::parse(raw.trim()).ok()?;
    let scheme = url.scheme().to_ascii_lowercase();
    let host = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let port = url.port_or_known_default()?;
    Some((scheme, host, port))
}

fn is_forbidden_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast(),
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_link_local() || mapped.is_unspecified() || mapped.is_multicast();
            }
            let seg0 = v6.segments()[0];
            (seg0 & 0xffc0) == 0xfe80 || v6.is_unspecified() || v6.is_multicast()
        }
    }
}

fn validate_provider_url(raw: &str) -> Result<(), String> {
    let url = tauri::Url::parse(raw.trim()).map_err(|e| format!("invalid provider URL: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("provider URL must use http or https".into());
    }
    let host_raw = url.host_str().ok_or("provider URL must include a host")?;
    let host = host_raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host == "metadata.google.internal" {
        return Err("provider URL host is not allowed".into());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err("provider URL cannot target a link-local or unspecified address".into());
        }
        return Ok(());
    }
    if let Some(port) = url.port_or_known_default() {
        if let Ok(addrs) = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)) {
            for addr in addrs {
                if is_forbidden_ip(addr.ip()) {
                    return Err("provider URL resolves to a disallowed address".into());
                }
            }
        }
    }
    Ok(())
}

/// Asks the saved provider and writes its answer down (`models::refresh`);
/// `saved` is the list to answer with if it refuses.
async fn ask(dir: &Path, saved: Providers, id: &str) -> Asked {
    match models::refresh(dir, id).await {
        Ok(providers) => Asked {
            providers,
            poll_error: None,
        },
        Err(e) => Asked {
            providers: Providers::load(dir).unwrap_or(saved),
            poll_error: Some(e.to_string()),
        },
    }
}

/// Provider list (§10).
#[tauri::command]
pub fn providers() -> Result<Providers, String> {
    Providers::load(&config_dir()?).map_err(|e| e.to_string())
}

/// Adds a provider or replaces one with the same name.
///
/// A new connection or a changed endpoint is asked on save, even if a previous
/// model list remains in the form after a failed draft lookup.
#[tauri::command]
pub async fn save_provider(app: tauri::AppHandle, spec: ProviderSpec) -> Result<Asked, String> {
    validate_provider_url(&spec.base_url)?;
    let dir = config_dir()?;
    let id = spec.id.clone();
    let (providers, needs_poll) = Providers::update(&dir, |providers| {
        let needs_poll = spec.models.is_empty()
            || providers.get(&id).is_none_or(|previous| {
                previous.base_url != spec.base_url
                    || previous.protocol != spec.protocol
                    || previous.headers != spec.headers
            });
        providers.put(spec);
        Ok(needs_poll)
    })
    .map_err(|e| e.to_string())?;

    let asked = if needs_poll {
        ask(&dir, providers, &id).await
    } else {
        Asked {
            providers,
            poll_error: None,
        }
    };
    announce(&app);
    Ok(asked)
}

/// Asks a provider in the list for its models and writes the answer down: the
/// "Ask" button on a row that has none yet. The list goes back either way, and
/// a refusal is said beside it rather than failing the command — the provider
/// is still there, only unasked.
#[tauri::command]
pub async fn ask_provider(app: tauri::AppHandle, id: String) -> Result<Asked, String> {
    let dir = config_dir()?;
    let providers = Providers::load(&dir).map_err(|e| e.to_string())?;
    if providers.get(&id).is_none() {
        return Err(format!("provider \"{id}\" is not in the list"));
    }
    let asked = ask(&dir, providers, &id).await;
    announce(&app);
    Ok(asked)
}

/// Re-runs smart auto-enable selection on a saved provider's models.
#[tauri::command]
pub async fn pick_current_models(app: tauri::AppHandle, id: String) -> Result<Providers, String> {
    let dir = config_dir()?;
    let providers = models::pick_current(&dir, &id)
        .await
        .map_err(|e| e.to_string())?;
    announce(&app);
    Ok(providers)
}

/// Enables a disabled model in `providers.json` (used for one-click enable in
/// the chat model selector).
#[tauri::command]
pub fn enable_model(
    app: tauri::AppHandle,
    provider: String,
    model: String,
) -> Result<Providers, String> {
    let dir = config_dir()?;
    let providers = models::set_model_enabled(&dir, &provider, &model, true)
        .map_err(|e| e.to_string())?;
    announce(&app);
    Ok(providers)
}

/// Lazily fetches available inference endpoints for an OpenRouter model
/// (`GET /api/v1/models/{author}/{slug}/endpoints`), cached in memory.
#[tauri::command]
pub async fn openrouter_model_endpoints(
    model_id: String,
    force_refresh: Option<bool>,
) -> Result<Vec<yaca_core::provider::openrouter::OpenRouterEndpoint>, String> {
    yaca_core::provider::openrouter::fetch_endpoints(&model_id, force_refresh.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_provider(app: tauri::AppHandle, id: String) -> Result<Providers, String> {
    let dir = config_dir()?;
    let (providers, ()) = Providers::update(&dir, |providers| providers.remove(&id))
        .map_err(|e| e.to_string())?;
    announce(&app);
    Ok(providers)
}

/// Asks a provider which models it serves (§10).
///
/// Takes the description from the form, not from the registry: the address and headers could only
/// have just been corrected, and the question has to go to the one being configured. The key
/// comes from the keychain under the same id; a provider that does not ask for a key does not need one.
///
/// The list is returned, not saved: until the person presses "Save",
/// nothing in the registry should change.
#[tauri::command]
pub async fn discover_models(spec: ProviderSpec) -> Result<Vec<ModelInfo>, String> {
    validate_provider_url(&spec.base_url)?;
    let stored = models::stored_key(&spec);
    if stored.is_some() {
        let dir = config_dir()?;
        let providers = Providers::load(&dir).map_err(|e| e.to_string())?;
        let defaults = Providers::default();
        let expected_origin = providers
            .get(&spec.id)
            .or_else(|| defaults.get(&spec.id))
            .and_then(|saved| endpoint_origin(&saved.base_url));
        let candidate_origin = endpoint_origin(&spec.base_url);
        if expected_origin.is_none() || expected_origin != candidate_origin {
            return Err(format!(
                "stored API key for \"{}\" cannot be sent to an unsaved endpoint origin; save the provider first",
                spec.id
            ));
        }
    }
    models::discover(&spec, stored.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// §10: the key goes into the system keychain, not into a file and not into process memory.
///
/// The provider is always named: a guessed one would store the key under the wrong name.
///
/// A key stored for a provider in the list is the moment there is something to
/// ask it with, so it is asked here and not by whichever window sent the key.
/// The name may also be no provider at all — the web search key goes through
/// this command — and then there is nobody to ask.
#[tauri::command]
pub async fn set_api_key(
    app: tauri::AppHandle,
    provider: String,
    key: String,
) -> Result<Asked, String> {
    secrets::store_api_key(&provider, &key).map_err(|e| e.to_string())?;

    let dir = config_dir()?;
    let providers = Providers::load(&dir).map_err(|e| e.to_string())?;
    if providers.get(&provider).is_none() {
        return Ok(Asked {
            providers,
            poll_error: None,
        });
    }
    let asked = ask(&dir, providers, &provider).await;
    announce(&app);
    Ok(asked)
}

#[tauri::command]
pub fn forget_api_key(provider: String) -> Result<(), String> {
    secrets::forget_api_key(&provider).map_err(|e| e.to_string())
}

/// Where the key came from: the keychain, an environment variable, or nowhere.
///
/// Not the key itself. The settings screen has to show that the key is there and where it came from —
/// and a key that has gone to the webview cannot be fetched back from there.
///
/// A provider that needs no key at all answers `not_needed`: "no key"
/// would be a warning about nothing for a local gateway.
#[tauri::command]
pub fn api_key_source(provider: String) -> Result<&'static str, String> {
    let providers = Providers::load(&config_dir()?).map_err(|e| e.to_string())?;
    let spec = providers
        .get(&provider)
        .ok_or_else(|| format!("provider \"{provider}\" is not in the list"))?;
    if !spec.needs_key() {
        return Ok("not_needed");
    }
    Ok(match secrets::key_source(&spec.id) {
        KeySource::Keychain => "keychain",
        KeySource::Environment => "environment",
        KeySource::None => "none",
    })
}

/// Where the web search key came from (§10).
///
/// A separate command, not `api_key_source("tavily")`: Tavily is not a provider and is not
/// in the registry, so the shared command would answer "not in the list" about a key that
/// is quietly sitting in the keychain. It is written and forgotten through the same
/// `set_api_key` and `forget_api_key` — the storage is one for everyone.
#[tauri::command]
pub fn search_key_source() -> &'static str {
    match secrets::key_source(secrets::TAVILY_ITEM) {
        KeySource::Keychain => "keychain",
        KeySource::Environment => "environment",
        KeySource::None => "none",
    }
}

/// Models of all providers (§7.1), and the router's model when `routing.json`
/// is usable. A broken file adds nothing here — `routing_status` is where that
/// is said, so the switcher can say why the model is not there.
#[tauri::command]
pub fn models() -> Result<Vec<ModelInfo>, String> {
    let providers = Providers::load(&config_dir()?).map_err(|e| e.to_string())?;
    let mut all = providers.all_models();
    all.extend(crate::routing::offered());
    let defaults = yaca_core::model_defaults::ModelDefaults::load(&config_dir()?).map_err(|e| e.to_string())?;
    for model in &mut all {
        if let Some(name) = defaults.names.get(&format!("{}\n{}", model.provider_id, model.id)) {
            model.display_name.clone_from(name);
        }
    }
    Ok(all)
}

/// Which of a provider's models are in memory right now (§7.1).
///
/// Asked when the model menu opens, never stored: `yaca_core::provider::models`
/// has the reason. A provider whose server keeps quiet about it answers with
/// an empty map, and the menu stops asking it for the rest of the run.
#[tauri::command]
pub async fn model_residency(provider: String) -> Result<HashMap<String, bool>, String> {
    let providers = Providers::load(&config_dir()?).map_err(|e| e.to_string())?;
    let spec = providers
        .get(&provider)
        .ok_or_else(|| format!("provider \"{provider}\" is not in the list"))?;
    models::residency(spec, models::stored_key(spec).as_deref())
        .await
        .map_err(|e| e.to_string())
}

fn chatgpt_cancel_slot() -> &'static std::sync::Mutex<Option<tokio_util::sync::CancellationToken>> {
    static SLOT: std::sync::OnceLock<
        std::sync::Mutex<Option<tokio_util::sync::CancellationToken>>,
    > = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

#[tauri::command]
pub fn chatgpt_auth_status() -> Result<yaca_core::provider::chatgpt_oauth::ChatGptAuthStatus, String> {
    yaca_core::provider::chatgpt_oauth::status(&config_dir()?).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn chatgpt_sign_in(
    app: tauri::AppHandle,
    profile_id: Option<String>,
) -> Result<yaca_core::provider::chatgpt_oauth::ChatGptAuthStatus, String> {
    let dir = config_dir()?;
    let cancel = tokio_util::sync::CancellationToken::new();
    {
        let mut slot = chatgpt_cancel_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = slot.replace(cancel.clone()) {
            prev.cancel();
        }
    }
    let result = yaca_core::provider::chatgpt_oauth::sign_in(
        &dir,
        profile_id.as_deref(),
        cancel.clone(),
        yaca_core::provider::chatgpt_oauth::open_in_browser,
    )
    .await;
    {
        let mut slot = chatgpt_cancel_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|c| c.is_cancelled() == cancel.is_cancelled()) {
            *slot = None;
        }
    }
    let status = result.map_err(|e| e.to_string())?;
    announce(&app);
    Ok(status)
}

#[tauri::command]
pub fn chatgpt_cancel_sign_in() {
    if let Some(token) = chatgpt_cancel_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        token.cancel();
    }
}

#[tauri::command]
pub fn chatgpt_set_active_profile(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<yaca_core::provider::chatgpt_oauth::ChatGptAuthStatus, String> {
    let status = yaca_core::provider::chatgpt_oauth::set_active_profile(&config_dir()?, &profile_id)
        .map_err(|e| e.to_string())?;
    announce(&app);
    Ok(status)
}

#[tauri::command]
pub async fn chatgpt_logout(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<yaca_core::provider::chatgpt_oauth::ChatGptLogoutResult, String> {
    let result = yaca_core::provider::chatgpt_oauth::logout(&config_dir()?, &profile_id)
        .await
        .map_err(|e| e.to_string())?;
    announce(&app);
    Ok(result)
}
