//! Cloud platform presets and wire adaptations for Google Vertex and Yandex AI Studio.
//!
//! Both platforms speak OpenAI-compatible Chat Completions with provider-specific
//! URL construction, authentication headers, model identifiers, and model discovery
//! behavior. Secrets never live in `providers.json`: auth headers use `{key}` and
//! are filled from the system keychain at request time.

use std::collections::BTreeMap;

use crate::intent::Effort;
use crate::provider::registry::ProviderSpec;
use crate::reasoning::ReasoningCapabilities;
use crate::usage::{
    ContextSource, FieldSource, ModelFacts, ModelFieldSources, ModelInfo, Pricing,
    DEFAULT_CONTEXT_MAX, DEFAULT_MAX_OUTPUT,
};

pub const GOOGLE_VERTEX_ID: &str = "google-vertex";
pub const YANDEX_AI_STUDIO_ID: &str = "yandex-ai-studio";

/// Placeholder project segment used before the user supplies a GCP project ID.
pub const VERTEX_PROJECT_PLACEHOLDER: &str = "PROJECT_ID";
pub const VERTEX_DEFAULT_BASE_URL: &str =
    "https://aiplatform.googleapis.com/v1/projects/PROJECT_ID/locations/global/endpoints/openapi";

pub const YANDEX_PAYG_BASE_URL: &str = "https://ai.api.cloud.yandex.net/v1";
pub const YANDEX_SUBSCRIPTION_BASE_URL: &str = "https://apps.ai.api.cloud.yandex.net/v1";

const VERTEX_GLOBAL_HOST: &str = "aiplatform.googleapis.com";
const VERTEX_US_HOST: &str = "aiplatform.us.rep.googleapis.com";
const VERTEX_EU_HOST: &str = "aiplatform.eu.rep.googleapis.com";

const YANDEX_PAYG_HOST: &str = "ai.api.cloud.yandex.net";
const YANDEX_SUBSCRIPTION_HOST: &str = "apps.ai.api.cloud.yandex.net";

/// Authentication scheme for Google Vertex AI's OpenAI-compatible endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VertexAuthMode {
    /// API key bound to a service account (`x-goog-api-key`, no `Authorization`).
    #[default]
    ApiKey,
    /// OAuth 2.0 access token (`Authorization: Bearer {key}`).
    OAuthToken,
}

/// Billing endpoint variant for Yandex AI Studio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum YandexBilling {
    #[default]
    Payg,
    Subscription,
}

/// Authentication scheme for Yandex AI Studio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum YandexAuthMode {
    #[default]
    ApiKey,
    IamToken,
}

/// Cloud-specific wire adjustments applied when building a Chat Completions body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestKind {
    Vertex,
    Yandex { folder_id: Option<String> },
}

/// Builds the Google Vertex OpenAI-compatible base URL (already includes `/v1`).
pub fn vertex_base_url(project_id: &str, location: &str) -> String {
    let project = project_id.trim();
    let project = if project.is_empty() {
        VERTEX_PROJECT_PLACEHOLDER
    } else {
        project
    };
    let loc = normalize_location(location);
    let host = match loc.as_str() {
        "global" => VERTEX_GLOBAL_HOST.to_string(),
        "us" => VERTEX_US_HOST.to_string(),
        "eu" => VERTEX_EU_HOST.to_string(),
        other => format!("{other}-aiplatform.googleapis.com"),
    };
    format!("https://{host}/v1/projects/{project}/locations/{loc}/endpoints/openapi")
}

/// Returns the default header overrides for Google Vertex.
pub fn vertex_headers(mode: VertexAuthMode) -> BTreeMap<String, String> {
    match mode {
        VertexAuthMode::ApiKey => BTreeMap::from([
            ("authorization".to_string(), String::new()),
            ("x-goog-api-key".to_string(), "{key}".to_string()),
        ]),
        VertexAuthMode::OAuthToken => {
            BTreeMap::from([("authorization".to_string(), "Bearer {key}".to_string())])
        }
    }
}

/// Builds the Yandex AI Studio OpenAI-compatible base URL (already includes `/v1`).
pub fn yandex_base_url(billing: YandexBilling) -> &'static str {
    match billing {
        YandexBilling::Payg => YANDEX_PAYG_BASE_URL,
        YandexBilling::Subscription => YANDEX_SUBSCRIPTION_BASE_URL,
    }
}

/// Returns the default header overrides for Yandex AI Studio.
pub fn yandex_headers(mode: YandexAuthMode, folder_id: Option<&str>) -> BTreeMap<String, String> {
    let auth = match mode {
        YandexAuthMode::ApiKey => "Api-Key {key}",
        YandexAuthMode::IamToken => "Bearer {key}",
    };
    let mut headers = BTreeMap::from([("authorization".to_string(), auth.to_string())]);
    if let Some(folder) = folder_id.map(str::trim).filter(|s| !s.is_empty()) {
        headers.insert("OpenAI-Project".to_string(), folder.to_string());
    }
    headers
}

/// Normalizes a Google Vertex Gemini model ID to `google/{model}` without duplication.
pub fn normalize_vertex_model(model: &str) -> String {
    let mut s = model.trim();
    if s.is_empty() {
        return String::new();
    }
    while let Some(rest) = strip_prefix_ci(s, "google/") {
        s = rest;
    }
    if s.is_empty() {
        return String::new();
    }
    format!("google/{s}")
}

/// Normalizes a Yandex AI Studio model ID to `gpt://{folder_id}/{model}` without duplication.
pub fn normalize_yandex_model(model: &str, folder_id: Option<&str>) -> String {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(folder) = folder_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return trimmed.to_string();
    };
    let prefix = format!("gpt://{folder}/");
    if let Some(rest) = trimmed.strip_prefix(&prefix) {
        let mut inner = rest;
        while let Some(next) = inner.strip_prefix(&prefix) {
            inner = next;
        }
        return format!("{prefix}{inner}");
    }
    if trimmed.starts_with("gpt://") {
        return trimmed.to_string();
    }
    format!("{prefix}{trimmed}")
}

/// Normalizes a model ID returned by Yandex `/v1/models` to a short slug when it
/// carries the configured folder's `gpt://{folder_id}/` prefix.
pub fn normalize_yandex_listed_id(id: &str, folder_id: Option<&str>) -> String {
    let trimmed = id.trim();
    if let Some(folder) = folder_id.map(str::trim).filter(|s| !s.is_empty()) {
        let prefix = format!("gpt://{folder}/");
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Extracts the configured Yandex `OpenAI-Project` folder ID, case-insensitively.
pub fn folder_id_of(spec: &ProviderSpec) -> Option<&str> {
    spec.headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("openai-project"))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

/// Returns the cloud request kind inferred from the endpoint URL (with preset fallback
/// for backward compatibility with manually configured entries).
pub fn request_kind(spec: &ProviderSpec) -> Option<RequestKind> {
    if is_vertex_url(&spec.base_url) || spec.id == GOOGLE_VERTEX_ID {
        return Some(RequestKind::Vertex);
    }
    if is_yandex_url(&spec.base_url) || spec.id == YANDEX_AI_STUDIO_ID {
        return Some(RequestKind::Yandex {
            folder_id: folder_id_of(spec).map(str::to_string),
        });
    }
    None
}

pub fn is_vertex(spec: &ProviderSpec) -> bool {
    spec.id == GOOGLE_VERTEX_ID || is_vertex_url(&spec.base_url)
}

pub fn is_yandex(spec: &ProviderSpec) -> bool {
    spec.id == YANDEX_AI_STUDIO_ID || is_yandex_url(&spec.base_url)
}

/// Whether `spec`'s endpoint serves a usable OpenAI-compatible `GET /models`.
///
/// Vertex's OpenAI-compatible endpoint answers 404 on `/models`, so discovery
/// returns the curated seed list directly without issuing an HTTP request.
pub fn supports_model_listing(spec: &ProviderSpec) -> bool {
    !is_vertex(spec)
}

/// Whether `base_url` points to an official Google Vertex or Yandex AI Studio host.
pub fn is_official_cloud_url(base_url: &str) -> bool {
    is_vertex_url(base_url) || is_yandex_url(base_url)
}

pub fn is_vertex_url(base_url: &str) -> bool {
    let Some(host) = host_of(base_url) else {
        return false;
    };
    host == VERTEX_GLOBAL_HOST
        || host == VERTEX_US_HOST
        || host == VERTEX_EU_HOST
        || host.ends_with("-aiplatform.googleapis.com")
}

pub fn is_yandex_url(base_url: &str) -> bool {
    matches!(
        host_of(base_url).as_deref(),
        Some(YANDEX_PAYG_HOST | YANDEX_SUBSCRIPTION_HOST)
    )
}

/// Extracts the Vertex location segment from `/locations/{location}/endpoints/openapi`.
pub fn vertex_location_of(base_url: &str) -> Option<String> {
    if !is_vertex_url(base_url) {
        return None;
    }
    let url = reqwest::Url::parse(base_url).ok()?;
    let segments: Vec<&str> = url.path_segments()?.collect();
    let idx = segments.iter().position(|s| *s == "locations")?;
    let loc = segments.get(idx + 1)?.trim();
    (!loc.is_empty()).then(|| loc.to_ascii_lowercase())
}

/// Whether the given normalized or raw Vertex model accepts `reasoning_effort: "minimal"`.
pub fn vertex_supports_minimal(model: &str) -> bool {
    let normalized = normalize_vertex_model(model);
    normalized == "google/gemini-helium"
}

/// Returns seed models for Google Vertex or Yandex AI Studio with `Default` provenance.
pub fn seed_models(spec: &ProviderSpec) -> Vec<ModelInfo> {
    if is_vertex(spec) {
        return vertex_seed_models(spec);
    }
    if is_yandex(spec) {
        return yandex_seed_models(spec);
    }
    Vec::new()
}

fn vertex_seed_models(spec: &ProviderSpec) -> Vec<ModelInfo> {
    let is_global = vertex_location_of(&spec.base_url)
        .is_none_or(|loc| loc == "global");
    // Regional endpoints (`us`, `eu`, `{region}`) carry a +10% surcharge over global.
    let (input, output, cache_read) = if is_global {
        (1.50, 7.50, 0.075)
    } else {
        (1.65, 8.25, 0.0825)
    };
    let make = |id: &str, name: &str, efforts: Vec<Effort>| -> ModelInfo {
        let pricing = Pricing::new(input, output);
        let reasoning = ReasoningCapabilities {
            supported_efforts: Some(efforts),
            default_effort: Some(Effort::High),
            default_enabled: Some(true),
            mandatory: false,
            supports_max_tokens: false,
        };
        let sources = ModelFieldSources {
            context: Some(FieldSource::Default),
            max_output: Some(FieldSource::Default),
            input_price: Some(FieldSource::Default),
            output_price: Some(FieldSource::Default),
            cache_read: Some(FieldSource::Default),
            cache_write: None,
            reasoning: Some(FieldSource::Default),
        };
        let facts = ModelFacts {
            reasoning: Some(reasoning.clone()),
            context_max: None,
            max_output: None,
            pricing: Some(pricing),
            supports_effort: Some(true),
            cache_read: Some(cache_read),
            cache_write: None,
            input_price: Some(input),
            output_price: Some(output),
            decision: None,
        };
        ModelInfo {
            reasoning: Some(reasoning),
            id: id.to_string(),
            provider_id: spec.id.clone(),
            display_name: name.to_string(),
            context_max: DEFAULT_CONTEXT_MAX,
            max_output: DEFAULT_MAX_OUTPUT,
            pricing,
            pricing_by_hand: false,
            supports_effort: true,
            supports_thinking: false,
            context_source: ContextSource::DefaultGuess,
            supports_images: true,
            by_hand: false,
            fetched: Some(facts),
            overrides: None,
            enabled: true,
            supported_parameters: None,
            input_modalities: None,
            expiration_date: None,
            cache_read: Some(cache_read),
            cache_write: None,
            decision: false,
            field_sources: Some(sources),
            openrouter_routing: None,
        }
    };

    vec![
        make(
            "google/gemini-helium",
            "Gemini Helium",
            vec![
                Effort::Minimal,
                Effort::Low,
                Effort::Medium,
                Effort::High,
                Effort::Extra,
            ],
        ),
        make(
            "google/gemini-4-hydrogen",
            "Gemini 4 Hydrogen",
            vec![Effort::Low, Effort::Medium, Effort::High, Effort::Extra],
        ),
    ]
}

fn yandex_seed_models(spec: &ProviderSpec) -> Vec<ModelInfo> {
    const SEED: &[(&str, &str, u32)] = &[
        ("aliceai-llm", "Alice AI LLM", 131_072),
        ("aliceai-llm-flash", "Alice AI LLM Flash", 65_536),
        ("yandexgpt-5.1", "YandexGPT Pro 5.1", 32_768),
        ("deepseek-v4.1-flash", "DeepSeek V4.1 Flash", 1_048_576),
        ("qwen4-35b-a3b", "Qwen4 35B A3B", 1_048_576),
        ("qwen3.6-35b-a3b", "Qwen3.6 35B", 262_144),
    ];

    SEED.iter()
        .map(|(id, name, context_max)| {
            let sources = ModelFieldSources {
                context: Some(FieldSource::Default),
                max_output: Some(FieldSource::Default),
                input_price: None,
                output_price: None,
                cache_read: None,
                cache_write: None,
                reasoning: None,
            };
            ModelInfo {
                reasoning: None,
                id: (*id).to_string(),
                provider_id: spec.id.clone(),
                display_name: (*name).to_string(),
                context_max: *context_max,
                max_output: DEFAULT_MAX_OUTPUT,
                // Do not invent Yandex prices; leave at 0 until reported or edited by hand.
                pricing: Pricing::new(0.0, 0.0),
                pricing_by_hand: false,
                supports_effort: false,
                supports_thinking: false,
                context_source: ContextSource::DefaultGuess,
                supports_images: true,
                by_hand: false,
                fetched: Some(ModelFacts::default()),
                overrides: None,
                enabled: true,
                supported_parameters: None,
                input_modalities: None,
                expiration_date: None,
                cache_read: None,
                cache_write: None,
                decision: false,
                field_sources: Some(sources),
                openrouter_routing: None,
            }
        })
        .collect()
}

fn normalize_location(location: &str) -> String {
    let loc = location.trim().to_ascii_lowercase();
    if loc.is_empty() {
        "global".to_string()
    } else {
        loc
    }
}

fn strip_prefix_ci<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if value.len() >= prefix.len()
        && value.is_char_boundary(prefix.len())
        && value[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&value[prefix.len()..])
    } else {
        None
    }
}

fn host_of(url: &str) -> Option<String> {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::registry::Protocol;

    fn spec(id: &str, base_url: &str, headers: BTreeMap<String, String>) -> ProviderSpec {
        ProviderSpec {
            id: id.into(),
            display_name: id.into(),
            protocol: Protocol::OpenAi,
            base_url: base_url.into(),
            headers,
            models: vec![],
            openrouter_routing: None,
            priority_paygo: false,
        }
    }

    #[test]
    fn vertex_base_urls_follow_location_rules_and_include_v1() {
        assert_eq!(
            vertex_base_url("my-proj", "global"),
            "https://aiplatform.googleapis.com/v1/projects/my-proj/locations/global/endpoints/openapi"
        );
        assert_eq!(
            vertex_base_url("my-proj", "us"),
            "https://aiplatform.us.rep.googleapis.com/v1/projects/my-proj/locations/us/endpoints/openapi"
        );
        assert_eq!(
            vertex_base_url("my-proj", "eu"),
            "https://aiplatform.eu.rep.googleapis.com/v1/projects/my-proj/locations/eu/endpoints/openapi"
        );
        assert_eq!(
            vertex_base_url("my-proj", "us-central1"),
            "https://us-central1-aiplatform.googleapis.com/v1/projects/my-proj/locations/us-central1/endpoints/openapi"
        );
        let s = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("my-proj", "global"),
            BTreeMap::new(),
        );
        assert_eq!(
            s.api("/chat/completions"),
            "https://aiplatform.googleapis.com/v1/projects/my-proj/locations/global/endpoints/openapi/chat/completions"
        );
    }

    #[test]
    fn yandex_base_urls_switch_between_payg_and_subscription() {
        assert_eq!(
            yandex_base_url(YandexBilling::Payg),
            "https://ai.api.cloud.yandex.net/v1"
        );
        assert_eq!(
            yandex_base_url(YandexBilling::Subscription),
            "https://apps.ai.api.cloud.yandex.net/v1"
        );
    }

    #[test]
    fn auth_headers_substitute_key_without_leaking_secrets_and_drop_empty_authorization() {
        let vertex_key = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("my-proj", "global"),
            vertex_headers(VertexAuthMode::ApiKey),
        );
        let headers = vertex_key.headers_for(Some("AIza-secret"));
        assert!(!headers.iter().any(|(k, _)| k == "authorization"));
        assert!(headers.contains(&("x-goog-api-key".into(), "AIza-secret".into())));
        assert!(!serde_json::to_string(&vertex_key)
            .unwrap()
            .contains("AIza-secret"));

        let vertex_oauth = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("my-proj", "global"),
            vertex_headers(VertexAuthMode::OAuthToken),
        );
        let headers = vertex_oauth.headers_for(Some("ya29-token"));
        assert!(headers.contains(&("authorization".into(), "Bearer ya29-token".into())));
        assert!(!headers.iter().any(|(k, _)| k == "x-goog-api-key"));

        let yandex_key = spec(
            YANDEX_AI_STUDIO_ID,
            yandex_base_url(YandexBilling::Payg),
            yandex_headers(YandexAuthMode::ApiKey, Some("b1g-folder")),
        );
        let headers = yandex_key.headers_for(Some("AQVN-secret"));
        assert!(headers.contains(&("authorization".into(), "Api-Key AQVN-secret".into())));
        assert!(headers.contains(&("openai-project".into(), "b1g-folder".into())));
        assert!(!serde_json::to_string(&yandex_key)
            .unwrap()
            .contains("AQVN-secret"));

        let yandex_iam = spec(
            YANDEX_AI_STUDIO_ID,
            yandex_base_url(YandexBilling::Subscription),
            yandex_headers(YandexAuthMode::IamToken, Some("b1g-folder")),
        );
        let headers = yandex_iam.headers_for(Some("t1.iam-token"));
        assert!(headers.contains(&("authorization".into(), "Bearer t1.iam-token".into())));
        assert!(headers.contains(&("openai-project".into(), "b1g-folder".into())));
    }

    #[test]
    fn model_id_normalization_never_duplicates_prefixes() {
        assert_eq!(
            normalize_vertex_model("gemini-helium"),
            "google/gemini-helium"
        );
        assert_eq!(
            normalize_vertex_model("google/gemini-helium"),
            "google/gemini-helium"
        );
        assert_eq!(
            normalize_vertex_model("google/google/gemini-4-hydrogen"),
            "google/gemini-4-hydrogen"
        );

        assert_eq!(
            normalize_yandex_model("aliceai-llm", Some("b1g123")),
            "gpt://b1g123/aliceai-llm"
        );
        assert_eq!(
            normalize_yandex_model("gpt://b1g123/aliceai-llm", Some("b1g123")),
            "gpt://b1g123/aliceai-llm"
        );
        assert_eq!(
            normalize_yandex_model("gpt://b1g123/gpt://b1g123/aliceai-llm", Some("b1g123")),
            "gpt://b1g123/aliceai-llm"
        );
        assert_eq!(
            normalize_yandex_model("gpt://other-folder/aliceai-llm", Some("b1g123")),
            "gpt://other-folder/aliceai-llm"
        );
        assert_eq!(
            normalize_yandex_listed_id("gpt://b1g123/yandexgpt-5.1", Some("b1g123")),
            "yandexgpt-5.1"
        );
        assert_eq!(
            normalize_yandex_listed_id("aliceai-llm-flash", Some("b1g123")),
            "aliceai-llm-flash"
        );
    }

    #[test]
    fn vertex_seed_pricing_reflects_global_vs_regional_surcharge() {
        let global = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("p", "global"),
            BTreeMap::new(),
        );
        let regional = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("p", "us"),
            BTreeMap::new(),
        );
        let eu = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("p", "eu"),
            BTreeMap::new(),
        );

        let g_models = seed_models(&global);
        assert_eq!(g_models.len(), 2);
        assert_eq!(g_models[0].id, "google/gemini-helium");
        assert_eq!(g_models[0].pricing, Pricing::new(1.50, 7.50));
        assert_eq!(g_models[0].cache_read, Some(0.075));
        assert_eq!(
            g_models[0].reasoning.as_ref().unwrap().default_effort,
            Some(Effort::High)
        );
        assert!(g_models[0]
            .reasoning
            .as_ref()
            .unwrap()
            .supported_efforts
            .as_ref()
            .unwrap()
            .contains(&Effort::Minimal));
        assert!(!g_models[1]
            .reasoning
            .as_ref()
            .unwrap()
            .supported_efforts
            .as_ref()
            .unwrap()
            .contains(&Effort::Minimal));
        assert!(!g_models[0].by_hand);
        assert_eq!(
            g_models[0].field_sources.as_ref().unwrap().input_price,
            Some(FieldSource::Default)
        );

        for s in [regional, eu] {
            let m = seed_models(&s);
            assert_eq!(m[0].pricing, Pricing::new(1.65, 8.25));
            assert_eq!(m[0].cache_read, Some(0.0825));
        }
    }

    #[test]
    fn yandex_seed_models_keep_zero_pricing_and_exact_slugs() {
        let s = spec(
            YANDEX_AI_STUDIO_ID,
            YANDEX_PAYG_BASE_URL,
            BTreeMap::new(),
        );
        let models = seed_models(&s);
        let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "aliceai-llm",
                "aliceai-llm-flash",
                "yandexgpt-5.1",
                "deepseek-v4.1-flash",
                "qwen4-35b-a3b",
                "qwen3.6-35b-a3b",
            ]
        );
        assert!(models
            .iter()
            .all(|m| m.pricing == Pricing::new(0.0, 0.0) && !m.by_hand));
        assert_eq!(models[0].context_max, 131_072);
        assert_eq!(models[1].context_max, 65_536);
        assert_eq!(models[2].context_max, 32_768);
        assert_eq!(models[3].context_max, 1_048_576);
        assert_eq!(models[4].context_max, 1_048_576);
        assert_eq!(models[5].context_max, 262_144);
    }

    #[test]
    fn vertex_disables_listing_and_recognizes_manual_vertex_by_url() {
        let manual = spec(
            "vertex",
            "https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1/endpoints/openapi",
            BTreeMap::new(),
        );
        assert!(!supports_model_listing(&manual));
        assert!(is_official_cloud_url(&manual.base_url));
        assert_eq!(request_kind(&manual), Some(RequestKind::Vertex));

        let yandex = spec(
            YANDEX_AI_STUDIO_ID,
            YANDEX_SUBSCRIPTION_BASE_URL,
            yandex_headers(YandexAuthMode::ApiKey, Some("b1g999")),
        );
        assert!(supports_model_listing(&yandex));
        assert!(is_official_cloud_url(&yandex.base_url));
        assert_eq!(
            request_kind(&yandex),
            Some(RequestKind::Yandex {
                folder_id: Some("b1g999".into())
            })
        );
    }

    #[test]
    fn vertex_priority_paygo_headers_and_serde_backwards_compat() {
        let mut s = spec(
            GOOGLE_VERTEX_ID,
            &vertex_base_url("my-proj", "global"),
            vertex_headers(VertexAuthMode::ApiKey),
        );
        let default_headers = s.headers_for(Some("AIza-secret"));
        assert!(!default_headers
            .iter()
            .any(|(k, _)| k == "x-vertex-ai-llm-request-type"));
        assert!(!default_headers
            .iter()
            .any(|(k, _)| k == "x-vertex-ai-llm-shared-request-type"));

        s.priority_paygo = true;
        let paygo_headers = s.headers_for(Some("AIza-secret"));
        assert!(paygo_headers.contains(&("x-vertex-ai-llm-request-type".into(), "shared".into())));
        assert!(paygo_headers.contains(&(
            "x-vertex-ai-llm-shared-request-type".into(),
            "priority".into()
        )));

        // Legacy JSON without priorityPaygo deserializes cleanly as false.
        let legacy_json = serde_json::json!({
            "id": GOOGLE_VERTEX_ID,
            "displayName": "Google Vertex",
            "protocol": "openai",
            "baseUrl": VERTEX_DEFAULT_BASE_URL,
            "headers": {},
            "models": []
        });
        let decoded: ProviderSpec = serde_json::from_value(legacy_json).unwrap();
        assert!(!decoded.priority_paygo);
        assert!(!decoded
            .headers_for(Some("k"))
            .iter()
            .any(|(k, _)| k == "x-vertex-ai-llm-request-type"));
    }
}
