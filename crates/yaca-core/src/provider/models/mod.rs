//! Asking a provider what it serves (§10).
//!
//! `providers.json` used to carry six hand-written numbers per model, and every
//! one of them was a guess that goes stale: a context window that grew, an
//! output cap that shrank, an `effort` a new model learned. Most endpoints
//! answer `GET /v1/models`; DeepSeek publishes a shared `GET /models` catalog.
//!
//! **What is asked for is what makes a model run.** Whether a model accepts
//! `output_config.effort` and adaptive thinking decides between an answer and a
//! 400, so those two are read carefully. The context window controls the
//! ring and automatic compaction, so a provider that keeps quiet about it gets a
//! million-token default rather than a refusal.
//!
//! Prices are not asked for because nobody serves them. Anthropic's Models API
//! has no price field at all, and the price list behind
//! [`unknown_model`](crate::usage::unknown_model) fills that in by model id; an
//! OpenAI-form gateway that *does* report prices — OpenRouter — is read for
//! them.
//!
//! Nothing here runs on its own. §7.1 reads the model list on every render, and
//! a list that costs a round trip would put the network in front of the window
//! opening. Discovery is an action: a button in the panel §10, and the moment a
//! key is saved — which is the moment there is finally something to ask with.
//! That second one is [`refresh`], and it is the core's to do rather than the
//! window's: `yaca key set` stores a key too, and a provider that is configured
//! from one front end and not from the other is two versions of the truth.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use super::cloud;
use super::http;
use super::registry::{Protocol, ProviderPoll, ProviderSpec, Providers};
use crate::error::{CoreError, ProviderError};
use crate::secrets;
use crate::usage::{ContextSource, FieldSource, ModelFacts, ModelFieldSources, ModelInfo};

mod anthropic;
mod catalog;
mod deepseek;
mod local;
mod models_dev;
mod openai;
pub(crate) mod price;
mod reasoning;
mod select;

use anthropic::anthropic;
use openai::openai;

/// Every model the provider says it serves.
///
/// The list is returned in the provider's own order: Anthropic answers newest
/// first, which is the order §7.1 should offer them in, and inventing a sort
/// would bury today's model under a decade of ids.
pub async fn discover(
    spec: &ProviderSpec,
    key: Option<&str>,
) -> Result<Vec<ModelInfo>, ProviderError> {
    if !cloud::supports_model_listing(spec) {
        let mut models = cloud::seed_models(spec);
        keep_hand_edits(&spec.models, &mut models);
        return Ok(models);
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| ProviderError::Network(e.to_string()))?;
    let mut models = if let Some(url) = deepseek::catalog_url(spec) {
        deepseek::discover(&client, spec, key, url).await?
    } else {
        match spec.protocol {
            Protocol::Anthropic => anthropic(&client, spec, key).await?,
            Protocol::OpenAi | Protocol::Decision => match openai(&client, spec, key).await {
                Ok(mut listed) if cloud::is_yandex(spec) => {
                    if listed.is_empty() {
                        let mut seed = cloud::seed_models(spec);
                        keep_hand_edits(&spec.models, &mut seed);
                        return Ok(seed);
                    }
                    normalize_yandex_models(spec, &mut listed);
                    listed
                }
                Err(ProviderError::Network(_)) if cloud::is_yandex(spec) => {
                    let mut seed = cloud::seed_models(spec);
                    keep_hand_edits(&spec.models, &mut seed);
                    return Ok(seed);
                }
                Ok(listed) => listed,
                Err(err) => return Err(err),
            },
        }
    };
    // Ollama and LM Studio say nothing about context on the OpenAI shape, and
    // their own endpoints do; the probe only fires for a loopback address.
    // Auto-compaction reads the same number (§5.11), so whatever is here is
    // what it compacts by.
    local::probe(spec, key, &mut models).await;
    // The local probe runs after the wire parser captured its facts. Preserve
    // the detected allocation before an external catalog fills the gaps.
    for model in &mut models {
        if model.context_source != ContextSource::DefaultGuess {
            if let Some(facts) = &mut model.fetched {
                facts.context_max = Some(model.context_max);
            }
            model
                .field_sources
                .get_or_insert_with(ModelFieldSources::default)
                .context = Some(FieldSource::ProviderApi);
        }
    }
    // What the provider left unsaid, from a public catalog: a gateway of one's
    // own answers ids and nothing else, and the panel has fields for the rest.
    let catalog = catalog::enrich(&client, spec, &mut models).await;
    for m in &mut models {
        m.provider_id = spec.id.clone();
    }
    // Smart auto-enable runs on initial discovery (no saved models yet).
    // On subsequent refreshes, preserve the user's enabled/disabled choices
    // and keep newly appeared models off so manual curation is never clobbered.
    if spec.models.is_empty() {
        select::apply_smart_selection(&mut models, &catalog, spec.protocol);
    } else {
        for m in &mut models {
            if spec.protocol.is_decision() || select::is_decision_candidate(m) {
                m.decision = true;
                if let Some(facts) = &mut m.fetched {
                    facts.decision = Some(true);
                }
            }
            m.enabled = false;
        }
    }
    keep_hand_edits(&spec.models, &mut models);
    Ok(models)
}

/// Merges a fresh answer into the rows saved before it (§10).
///
/// Three states per number, and they must not be confused:
///
/// - `fetched` — what the provider (or a public catalog) answered just now;
/// - `overrides` — what a person set by hand;
/// - the numbers the session runs on: `override ?? fetched ?? default`.
///
/// A refresh replaces the first and leaves the second alone: an edit somebody
/// made on purpose is not undone by the provider answering again. That was the
/// bug the panel kept reporting — a maximum output or a capability typed in by
/// hand was back to the provider's word after the next poll, because nothing
/// recorded that it was an edit.
///
/// A row added by hand is kept even when the address never lists it, and stays
/// marked as such.
pub fn keep_hand_edits(saved: &[ModelInfo], models: &mut Vec<ModelInfo>) {
    for model in models.iter_mut() {
        model.fetched = Some(ModelFacts::of(model));
        if let Some(previous) = saved.iter().find(|p| p.id == model.id) {
            model.overrides = hand_edits(previous);
            model.enabled = previous.enabled;
            model.by_hand = previous.by_hand;
            model.openrouter_routing = previous.openrouter_routing.clone();
            if previous.by_hand {
                model.display_name = previous.display_name.clone();
                model.supported_parameters = previous.supported_parameters.clone();
                model.input_modalities = previous.input_modalities.clone();
                model.supports_images = previous.supports_images;
                model.supports_thinking = previous.supports_thinking;
                model.decision = previous.decision;
            }
        }
        model.apply_overrides();
    }
    for previous in saved {
        if previous.by_hand && !models.iter().any(|m| m.id == previous.id) {
            models.push(previous.clone());
        }
    }
}

/// The hand edits of a saved row.
///
/// Includes the ones written before `overrides` existed: `context_source: hand`
/// and `pricing_by_hand` were the only marks of an edit then, and the number
/// beside each mark is the edit itself.
fn hand_edits(previous: &ModelInfo) -> Option<ModelFacts> {
    let mut facts = previous.overrides.clone().unwrap_or_default();
    if facts.context_max.is_none() && previous.context_source == ContextSource::Hand {
        facts.context_max = Some(previous.context_max);
    }
    if facts.pricing.is_none()
        && facts.input_price.is_none()
        && facts.output_price.is_none()
        && previous.pricing_by_hand
    {
        facts.pricing = Some(previous.pricing);
    }
    (!facts.is_empty()).then_some(facts)
}

/// Asks a saved provider for its models and writes the answer into
/// `providers.json` in `dir`.
///
/// A refusal keeps the previous models and records the failed lookup separately.
pub async fn refresh(dir: &Path, id: &str) -> Result<Providers, CoreError> {
    let missing = || CoreError::Config(format!("provider «{id}» is not in the list"));

    let spec = Providers::load(dir)?.get(id).cloned().ok_or_else(missing)?;
    let answer = if spec.is_chatgpt_subscription() {
        match crate::provider::chatgpt_oauth::active_bearer(dir).await {
            Ok(token) => discover(&spec, Some(&token)).await,
            Err(e) => Err(ProviderError::Config(e.to_string())),
        }
    } else {
        discover(&spec, stored_key(&spec).as_deref()).await
    };

    // Serialize load-modify-save through `Providers::update` so concurrent saves
    // or other refreshes are never overwritten by a stale copy from before the
    // network round trip.
    let (providers, result) = Providers::update(dir, |providers| {
        let current = providers
            .list
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(missing)?;
        // An in-flight response for an old endpoint cannot describe a newly edited one.
        if current.base_url != spec.base_url
            || current.protocol != spec.protocol
            || current.headers != spec.headers
        {
            return Err(CoreError::Config(
                "provider changed during model lookup; retry".into(),
            ));
        }
        let poll = ProviderPoll {
            checked_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            error: answer.as_ref().err().map(ToString::to_string),
        };
        let result = match answer {
            Ok(mut models) => {
                keep_hand_edits(&current.models, &mut models);
                current.models = models;
                Ok(())
            }
            Err(error) => Err(CoreError::from(error)),
        };
        providers.polls.insert(id.to_string(), poll);
        Ok(result)
    })?;
    result?;
    Ok(providers)
}

/// Re-runs smart auto-enable selection on a saved provider's current model list
/// without overwriting manual field overrides or hand-added rows.
pub async fn pick_current(dir: &Path, id: &str) -> Result<Providers, CoreError> {
    let missing = || CoreError::Config(format!("provider «{id}» is not in the list"));
    let spec = Providers::load(dir)?.get(id).cloned().ok_or_else(missing)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| ProviderError::Network(e.to_string()))?;
    let catalog = catalog::load_for_provider(&client, &spec).await;

    let (providers, ()) = Providers::update(dir, |providers| {
        let current = providers
            .list
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(missing)?;
        let by_hand_enabled: HashMap<String, bool> = current
            .models
            .iter()
            .filter(|m| m.by_hand)
            .map(|m| (m.id.clone(), m.enabled))
            .collect();
        select::apply_smart_selection(&mut current.models, &catalog, current.protocol);
        for model in &mut current.models {
            if let Some(&was_enabled) = by_hand_enabled.get(&model.id) {
                model.enabled = was_enabled;
            }
            model.apply_overrides();
        }
        Ok(())
    })?;
    Ok(providers)
}

/// Flips a single model's `enabled` flag in `providers.json`.
pub fn set_model_enabled(
    dir: &Path,
    provider_id: &str,
    model_id: &str,
    enabled: bool,
) -> Result<Providers, CoreError> {
    let (providers, ()) = Providers::update(dir, |providers| {
        let spec = providers
            .list
            .iter_mut()
            .find(|p| p.id == provider_id)
            .ok_or_else(|| CoreError::Config(format!("provider «{provider_id}» is not in the list")))?;
        let model = spec
            .models
            .iter_mut()
            .find(|m| m.id == model_id)
            .ok_or_else(|| {
                CoreError::Config(format!(
                    "provider «{provider_id}» has no model «{model_id}»"
                ))
            })?;
        model.enabled = enabled;
        Ok(())
    })?;
    Ok(providers)
}

/// The key a request to this provider goes with: none for one that does not
/// ask for it, so a local gateway never touches the keychain.
pub fn stored_key(spec: &ProviderSpec) -> Option<String> {
    spec.needs_key()
        .then(|| secrets::api_key(&spec.id).0)
        .flatten()
}

/// Which of the provider's models are in memory right now, by id (§7.1).
///
/// Only a server that says gets an answer: a local one reports `loaded` per
/// model, and picking one that is not loaded costs a long load or an error.
/// The field is not in the OpenAI shape, so anyone else answers with an
/// empty map, and so does Anthropic, which serves every model it lists.
///
/// Kept out of [`ModelInfo`] on purpose. That is saved to `providers.json`,
/// and residency is live state: stale the moment it is written down. So it is
/// asked for when the model menu opens, and never stored.
pub async fn residency(
    spec: &ProviderSpec,
    key: Option<&str>,
) -> Result<HashMap<String, bool>, ProviderError> {
    match spec.protocol {
        Protocol::Anthropic => Ok(HashMap::new()),
        Protocol::OpenAi
            if deepseek::catalog_url(spec).is_some() || !cloud::supports_model_listing(spec) =>
        {
            Ok(HashMap::new())
        }
        Protocol::OpenAi | Protocol::Decision => {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            openai::residency(&client, spec, key).await
        }
    }
}

/// A `GET` of a protocol path ([`ProviderSpec::api`]), asking for JSON rather
/// than a stream.
///
/// The protocol's own `accept: text/event-stream` is for `/v1/messages`; a
/// gateway that takes it literally here answers 406.
async fn get(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    key: Option<&str>,
    path: &str,
) -> Result<Value, ProviderError> {
    let url = spec.api(path);
    let mut headers = http::header_map(spec, key)?;
    // The ChatGPT subscription preset sets `authorization: ""` so it never
    // asks for an API key; attach its OAuth bearer token explicitly here.
    if spec.is_chatgpt_subscription() {
        if let Some(tok) = key.filter(|k| !k.trim().is_empty()) {
            let value = reqwest::header::HeaderValue::from_str(&format!("Bearer {tok}"))
                .map_err(|e| ProviderError::Config(format!("invalid bearer token header: {e}")))?;
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
    }
    get_at(client, spec, key, &url, headers).await
}

async fn get_at(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    key: Option<&str>,
    url: &str,
    mut headers: reqwest::header::HeaderMap,
) -> Result<Value, ProviderError> {
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/json"),
    );

    let resp = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(http::network_error)?;

    let resp = http::check_status(resp, spec, key).await?;
    let text = resp
        .text()
        .await
        .map_err(http::network_error)?;

    serde_json::from_str(&text).map_err(|e| {
        ProviderError::Config(format!(
            "{url} answered with JSON that the model list does not expect: {e}"
        ))
    })
}

fn normalize_yandex_models(spec: &ProviderSpec, models: &mut [ModelInfo]) {
    let folder = cloud::folder_id_of(spec);
    for model in models {
        let raw_id = model.id.clone();
        let normalized = cloud::normalize_yandex_listed_id(&raw_id, folder);
        if normalized != raw_id {
            if model.display_name == raw_id {
                model.display_name = normalized.clone();
            }
            model.id = normalized;
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, ProviderError> {
    serde_json::from_value(value)
        .map_err(|e| ProviderError::Config(format!("the model list could not be parsed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::cloud::{
        vertex_base_url, GOOGLE_VERTEX_ID, YANDEX_AI_STUDIO_ID,
    };
    use crate::usage::unknown_model;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn vertex_discover_returns_seed_without_http_and_keeps_hand_edits() {
        let mut custom = unknown_model("google/my-tuned");
        custom.by_hand = true;
        let mut edited = unknown_model("google/gemini-helium");
        edited.enabled = false;
        edited.overrides = Some(ModelFacts {
            max_output: Some(32_768),
            ..Default::default()
        });
        let spec = ProviderSpec {
            id: GOOGLE_VERTEX_ID.into(),
            display_name: "Google Vertex".into(),
            protocol: Protocol::OpenAi,
            base_url: vertex_base_url("proj", "global"),
            headers: BTreeMap::new(),
            models: vec![edited, custom],
            openrouter_routing: None,
            priority_paygo: false,
        };
        let models = discover(&spec, None).await.unwrap();
        let helium = models.iter().find(|m| m.id == "google/gemini-helium").unwrap();
        assert!(!helium.enabled);
        assert_eq!(helium.max_output, 32_768);
        assert!(models.iter().any(|m| m.id == "google/gemini-4-hydrogen"));
        assert!(models.iter().any(|m| m.id == "google/my-tuned" && m.by_hand));
    }

    #[test]
    fn yandex_listed_models_strip_matching_folder_uri_only() {
        let spec = ProviderSpec {
            id: YANDEX_AI_STUDIO_ID.into(),
            display_name: "Yandex AI Studio".into(),
            protocol: Protocol::OpenAi,
            base_url: cloud::YANDEX_PAYG_BASE_URL.into(),
            headers: cloud::yandex_headers(cloud::YandexAuthMode::ApiKey, Some("b1g123")),
            models: vec![],
            openrouter_routing: None,
            priority_paygo: false,
        };
        let mut models = vec![
            unknown_model("gpt://b1g123/aliceai-llm"),
            unknown_model("deepseek-v4.1-flash"),
            unknown_model("gpt://other/custom-model"),
        ];
        normalize_yandex_models(&spec, &mut models);
        assert_eq!(models[0].id, "aliceai-llm");
        assert_eq!(models[0].display_name, "aliceai-llm");
        assert_eq!(models[1].id, "deepseek-v4.1-flash");
        assert_eq!(models[2].id, "gpt://other/custom-model");
    }

    async fn serve_once(status: &str, body: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    }

    fn yandex_spec(base_url: String) -> ProviderSpec {
        ProviderSpec {
            id: YANDEX_AI_STUDIO_ID.into(),
            display_name: "Yandex AI Studio".into(),
            protocol: Protocol::OpenAi,
            base_url,
            headers: cloud::yandex_headers(cloud::YandexAuthMode::ApiKey, Some("b1g123")),
            models: vec![],
            openrouter_routing: None,
            priority_paygo: false,
        }
    }

    #[tokio::test]
    async fn yandex_discover_falls_back_on_empty_list_and_network_error_but_propagates_401() {
        let empty_url = serve_once("200 OK", r#"{"object":"list","data":[]}"#).await;
        let models = discover(&yandex_spec(empty_url), Some("secret"))
            .await
            .unwrap();
        assert!(models.iter().any(|m| m.id == "aliceai-llm"));

        let unauth_url =
            serve_once("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#).await;
        let err = discover(&yandex_spec(unauth_url), Some("secret"))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Http { status: 401, .. }));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_addr = listener.local_addr().unwrap();
        drop(listener);
        let fallback = discover(
            &yandex_spec(format!("http://{closed_addr}/v1")),
            Some("secret"),
        )
        .await
        .unwrap();
        assert!(fallback.iter().any(|m| m.id == "yandexgpt-5.1"));
    }
}
