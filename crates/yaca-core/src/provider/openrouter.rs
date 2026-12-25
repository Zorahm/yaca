//! OpenRouter Provider Routing configuration, request assembly, and lazy
//! `/api/v1/models/{author}/{slug}/endpoints` lookup with in-memory caching.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::error::ProviderError;
use crate::provider::models::price::per_million;
use crate::provider::registry::ProviderSpec;
use crate::usage::Pricing;

const OPENROUTER_HOST: &str = "openrouter.ai";
/// In-memory cache TTL for `/models/{author}/{slug}/endpoints` responses.
const ENDPOINTS_CACHE_TTL: Duration = Duration::from_secs(8 * 60);

fn yes() -> bool {
    true
}

/// Global sorting priority for OpenRouter Provider Routing (`provider.sort`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OpenRouterSort {
    #[default]
    Auto,
    Price,
    Throughput,
    Latency,
}

impl OpenRouterSort {
    pub fn as_api(self) -> Option<&'static str> {
        match self {
            OpenRouterSort::Auto => None,
            OpenRouterSort::Price => Some("price"),
            OpenRouterSort::Throughput => Some("throughput"),
            OpenRouterSort::Latency => Some("latency"),
        }
    }
}

/// Global provider-level routing preferences for OpenRouter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OpenRouterRouting {
    #[serde(default)]
    pub sort: OpenRouterSort,
    /// When true, sends `"data_collection": "deny"`.
    #[serde(default)]
    pub deny_data_collection: bool,
    /// When true, sends `"zdr": true`.
    #[serde(default)]
    pub zdr: bool,
    /// Provider slugs ignored across all OpenRouter requests.
    #[serde(default)]
    pub ignore: Vec<String>,
}

impl OpenRouterRouting {
    pub fn is_default(&self) -> bool {
        self.sort == OpenRouterSort::Auto
            && !self.deny_data_collection
            && !self.zdr
            && self.ignore.iter().all(|s| s.trim().is_empty())
    }
}

/// Per-model inference provider routing override for OpenRouter models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OpenRouterModelRouting {
    /// Preferred inference provider slugs/tags in priority order. Empty = Auto.
    #[serde(default)]
    pub providers: Vec<String>,
    /// When true, sends `order` + `allow_fallbacks: true`.
    /// When false, sends `only` + `allow_fallbacks: false`.
    #[serde(default = "yes")]
    pub allow_fallbacks: bool,
}

impl Default for OpenRouterModelRouting {
    fn default() -> Self {
        Self {
            providers: Vec::new(),
            allow_fallbacks: true,
        }
    }
}

impl OpenRouterModelRouting {
    pub fn is_default(&self) -> bool {
        self.providers.iter().all(|s| s.trim().is_empty())
    }
}

/// One available inference endpoint returned by OpenRouter
/// `GET /api/v1/models/{author}/{slug}/endpoints`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OpenRouterEndpoint {
    pub name: String,
    pub provider_name: String,
    pub tag: String,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u32>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_completion_tokens: Option<u32>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

/// Whether `base_url` points to OpenRouter (`openrouter.ai`).
pub fn is_openrouter_url(base_url: &str) -> bool {
    let after_scheme = base_url
        .trim()
        .split_once("://")
        .map_or(base_url.trim(), |(_, rest)| rest);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    host == OPENROUTER_HOST || host.ends_with(".openrouter.ai")
}

/// Whether a provider spec targets OpenRouter.
pub fn is_openrouter_spec(spec: &ProviderSpec) -> bool {
    spec.id.eq_ignore_ascii_case("openrouter") || is_openrouter_url(&spec.base_url)
}

fn normalize_slugs(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// Base provider slug before an optional quantization tag (`deepinfra/fp8` -> `deepinfra`).
fn base_slug(slug: &str) -> &str {
    slug.split('/').next().unwrap_or(slug)
}

fn conflicts_with_selected(ignored: &str, selected: &[String]) -> bool {
    let ig_lower = ignored.to_ascii_lowercase();
    let ig_base = base_slug(&ig_lower);
    selected.iter().any(|sel| {
        let sel_lower = sel.to_ascii_lowercase();
        sel_lower == ig_lower || base_slug(&sel_lower) == ig_lower || sel_lower == ig_base
    })
}

/// Builds the OpenRouter `provider` request parameter by merging global
/// OpenRouter settings with per-model overrides.
///
/// Returns `None` when every setting is at its default so no empty `provider`
/// object is serialized into the request body.
pub fn build_provider_param(
    global: Option<&OpenRouterRouting>,
    model: Option<&OpenRouterModelRouting>,
) -> Option<Value> {
    let selected = model
        .map(|m| normalize_slugs(&m.providers))
        .unwrap_or_default();
    let allow_fallbacks = model.map_or(true, |m| m.allow_fallbacks);

    let mut obj = Map::new();

    if !selected.is_empty() {
        let wire_list = Value::Array(selected.iter().cloned().map(Value::String).collect());
        if allow_fallbacks {
            obj.insert("order".into(), wire_list);
            obj.insert("allow_fallbacks".into(), Value::Bool(true));
        } else {
            obj.insert("only".into(), wire_list);
            obj.insert("allow_fallbacks".into(), Value::Bool(false));
            // Per OpenRouter routing rules, `sort` only applies alongside `only`
            // when multiple allowed providers exist to rank between.
            if selected.len() > 1 {
                if let Some(sort) = global.and_then(|g| g.sort.as_api()) {
                    obj.insert("sort".into(), Value::String(sort.into()));
                }
            }
        }
    } else if let Some(sort) = global.and_then(|g| g.sort.as_api()) {
        obj.insert("sort".into(), Value::String(sort.into()));
    }

    if let Some(g) = global {
        if g.deny_data_collection {
            obj.insert("data_collection".into(), Value::String("deny".into()));
        }
        if g.zdr {
            obj.insert("zdr".into(), Value::Bool(true));
        }
        let ignored: Vec<String> = normalize_slugs(&g.ignore)
            .into_iter()
            .filter(|slug| !conflicts_with_selected(slug, &selected))
            .collect();
        if !ignored.is_empty() {
            obj.insert(
                "ignore".into(),
                Value::Array(ignored.into_iter().map(Value::String).collect()),
            );
        }
    }

    (!obj.is_empty()).then_some(Value::Object(obj))
}

struct CachedEndpoints {
    fetched_at: Instant,
    endpoints: Vec<OpenRouterEndpoint>,
}

fn endpoints_cache() -> &'static Mutex<HashMap<String, CachedEndpoints>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedEndpoints>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Extracts `(author, slug)` for OpenRouter's `/models/{author}/{slug}/endpoints`
/// endpoint, stripping any `:variant` suffix (such as `:free` or `:nitro`).
pub fn model_endpoint_parts(model_id: &str) -> Option<(&str, &str)> {
    let trimmed = model_id.trim();
    let base = trimmed.split(':').next().unwrap_or(trimmed);
    let (author, slug) = base.split_once('/')?;
    if author.is_empty() || slug.is_empty() || slug.contains('/') {
        return None;
    }
    Some((author, slug))
}

/// Fetches available inference endpoints for an OpenRouter model with an
/// 8-minute in-memory cache. Pass `force_refresh = true` to bypass the cache.
pub async fn fetch_endpoints(
    model_id: &str,
    force_refresh: bool,
) -> Result<Vec<OpenRouterEndpoint>, ProviderError> {
    let (author, slug) = model_endpoint_parts(model_id).ok_or_else(|| {
        ProviderError::Protocol(format!(
            "OpenRouter model id must have author/slug format: {model_id}"
        ))
    })?;
    let cache_key = format!("{}/{}", author.to_ascii_lowercase(), slug.to_ascii_lowercase());

    if !force_refresh {
        if let Ok(guard) = endpoints_cache().lock() {
            if let Some(entry) = guard.get(&cache_key) {
                if entry.fetched_at.elapsed() < ENDPOINTS_CACHE_TTL {
                    return Ok(entry.endpoints.clone());
                }
            }
        }
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| ProviderError::Network(e.to_string()))?;

    let url = format!(
        "https://{OPENROUTER_HOST}/api/v1/models/{author}/{slug}/endpoints"
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| ProviderError::Network(e.to_string()))?;

    let status = resp.status();
    if !status.is_success() {
        let message = resp.text().await.unwrap_or_default();
        return Err(ProviderError::Http {
            status: status.as_u16(),
            message,
            retry_after_s: None,
        });
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| ProviderError::Protocol(format!("invalid endpoints JSON: {e}")))?;
    let endpoints = parse_endpoints(&body);

    if let Ok(mut guard) = endpoints_cache().lock() {
        guard.insert(
            cache_key,
            CachedEndpoints {
                fetched_at: Instant::now(),
                endpoints: endpoints.clone(),
            },
        );
    }

    Ok(endpoints)
}

/// Parses the JSON payload of `GET /api/v1/models/{author}/{slug}/endpoints`.
pub fn parse_endpoints(body: &Value) -> Vec<OpenRouterEndpoint> {
    let raw_list = body
        .get("data")
        .and_then(|d| d.get("endpoints").or(Some(d)))
        .and_then(Value::as_array)
        .or_else(|| body.get("endpoints").and_then(Value::as_array));

    let Some(items) = raw_list else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let provider_name = item
            .get("provider_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| provider_name.clone());

        let tag = item
            .get("tag")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| provider_name.as_deref().map(slugify_provider));

        let (Some(provider_name), Some(name), Some(tag)) = (provider_name, name, tag) else {
            continue;
        };

        let quantization = item
            .get("quantization")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
            .map(String::from);

        let context_length = item
            .get("context_length")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0);

        let max_completion_tokens = item
            .get("max_completion_tokens")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0);

        let pricing = parse_endpoint_pricing(item.get("pricing"));

        let status = item
            .get("status")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok());

        out.push(OpenRouterEndpoint {
            name,
            provider_name,
            tag,
            quantization,
            context_length,
            max_completion_tokens,
            pricing,
            status,
        });
    }

    out
}

fn parse_endpoint_pricing(value: Option<&Value>) -> Option<Pricing> {
    let obj = value?.as_object()?;
    let read = |key: &str| -> Option<f64> {
        let v = obj.get(key)?;
        if let Some(s) = v.as_str() {
            per_million(Some(s))
        } else {
            v.as_f64()
                .filter(|n| n.is_finite())
                .map(|n| if n < 0.0 { n } else { n * 1_000_000.0 })
        }
    };
    let input = read("prompt")?;
    let output = read("completion")?;
    let cache_read = read("input_cache_read").filter(|v| *v >= 0.0);
    let cache_write = read("input_cache_write").filter(|v| *v >= 0.0);
    Some(Pricing {
        input,
        output,
        cache_read,
        cache_write,
    })
}

fn slugify_provider(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn default_settings_omit_provider_object() {
        assert_eq!(build_provider_param(None, None), None);
        assert_eq!(
            build_provider_param(Some(&OpenRouterRouting::default()), None),
            None
        );
        assert_eq!(
            build_provider_param(
                Some(&OpenRouterRouting::default()),
                Some(&OpenRouterModelRouting::default()),
            ),
            None
        );
        let blank = OpenRouterRouting {
            sort: OpenRouterSort::Auto,
            deny_data_collection: false,
            zdr: false,
            ignore: vec!["  ".into(), "".into()],
        };
        assert_eq!(build_provider_param(Some(&blank), None), None);
    }

    #[test]
    fn global_routing_settings_serialize_cleanly() {
        let global = OpenRouterRouting {
            sort: OpenRouterSort::Throughput,
            deny_data_collection: true,
            zdr: true,
            ignore: vec!["deepinfra".into(), "  together ".into(), "DeepInfra".into()],
        };
        assert_eq!(
            build_provider_param(Some(&global), None),
            Some(json!({
                "sort": "throughput",
                "data_collection": "deny",
                "zdr": true,
                "ignore": ["deepinfra", "together"],
            }))
        );
    }

    #[test]
    fn model_order_with_fallbacks_overrides_global_sort() {
        let global = OpenRouterRouting {
            sort: OpenRouterSort::Price,
            deny_data_collection: true,
            zdr: false,
            ignore: vec!["novita".into()],
        };
        let model = OpenRouterModelRouting {
            providers: vec!["anthropic".into(), "amazon-bedrock".into()],
            allow_fallbacks: true,
        };
        assert_eq!(
            build_provider_param(Some(&global), Some(&model)),
            Some(json!({
                "order": ["anthropic", "amazon-bedrock"],
                "allow_fallbacks": true,
                "data_collection": "deny",
                "ignore": ["novita"],
            }))
        );
    }

    #[test]
    fn model_only_single_provider_omits_sort_and_disables_fallbacks() {
        let global = OpenRouterRouting {
            sort: OpenRouterSort::Latency,
            ..Default::default()
        };
        let model = OpenRouterModelRouting {
            providers: vec!["anthropic".into()],
            allow_fallbacks: false,
        };
        assert_eq!(
            build_provider_param(Some(&global), Some(&model)),
            Some(json!({
                "only": ["anthropic"],
                "allow_fallbacks": false,
            }))
        );
    }

    #[test]
    fn model_only_multiple_providers_preserves_global_sort() {
        let global = OpenRouterRouting {
            sort: OpenRouterSort::Price,
            ..Default::default()
        };
        let model = OpenRouterModelRouting {
            providers: vec!["anthropic".into(), "google-vertex".into()],
            allow_fallbacks: false,
        };
        assert_eq!(
            build_provider_param(Some(&global), Some(&model)),
            Some(json!({
                "only": ["anthropic", "google-vertex"],
                "allow_fallbacks": false,
                "sort": "price",
            }))
        );
    }

    #[test]
    fn explicit_model_provider_is_removed_from_global_ignore() {
        let global = OpenRouterRouting {
            ignore: vec!["deepinfra".into(), "novita".into()],
            ..Default::default()
        };
        let model = OpenRouterModelRouting {
            providers: vec!["deepinfra/fp8".into()],
            allow_fallbacks: false,
        };
        assert_eq!(
            build_provider_param(Some(&global), Some(&model)),
            Some(json!({
                "only": ["deepinfra/fp8"],
                "allow_fallbacks": false,
                "ignore": ["novita"],
            }))
        );
    }

    #[test]
    fn parses_openrouter_endpoints_payload() {
        let payload = json!({
            "data": {
                "id": "anthropic/claude-sonnet-4",
                "endpoints": [
                    {
                        "name": "Anthropic | anthropic/claude-sonnet-4",
                        "provider_name": "Anthropic",
                        "tag": "anthropic",
                        "quantization": null,
                        "context_length": 200000,
                        "max_completion_tokens": 64000,
                        "pricing": {
                            "prompt": "0.000003",
                            "completion": "0.000015",
                            "input_cache_read": "0.0000003",
                            "input_cache_write": "0.00000375"
                        },
                        "status": 0
                    },
                    {
                        "name": "DeepInfra | anthropic/claude-sonnet-4",
                        "provider_name": "DeepInfra",
                        "tag": "deepinfra/fp8",
                        "quantization": "fp8",
                        "context_length": 128000,
                        "pricing": {
                            "prompt": "0.000002",
                            "completion": "0.000010"
                        }
                    },
                    {
                        "name": "Broken entry without provider"
                    }
                ]
            }
        });

        let parsed = parse_endpoints(&payload);
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].provider_name, "Anthropic");
        assert_eq!(parsed[0].tag, "anthropic");
        assert_eq!(parsed[0].quantization, None);
        assert_eq!(parsed[0].context_length, Some(200_000));
        assert_eq!(parsed[0].max_completion_tokens, Some(64_000));
        assert_eq!(
            parsed[0].pricing,
            Some(Pricing {
                input: 3.0,
                output: 15.0,
                cache_read: Some(0.3),
                cache_write: Some(3.75),
            })
        );

        assert_eq!(parsed[1].provider_name, "DeepInfra");
        assert_eq!(parsed[1].tag, "deepinfra/fp8");
        assert_eq!(parsed[1].quantization.as_deref(), Some("fp8"));
        assert_eq!(parsed[1].context_length, Some(128_000));
        assert_eq!(parsed[1].pricing, Some(Pricing::new(2.0, 10.0)));
    }

    #[test]
    fn model_endpoint_parts_strips_variant_suffix() {
        assert_eq!(
            model_endpoint_parts("anthropic/claude-sonnet-4:nitro"),
            Some(("anthropic", "claude-sonnet-4"))
        );
        assert_eq!(
            model_endpoint_parts("deepseek/deepseek-r1"),
            Some(("deepseek", "deepseek-r1"))
        );
        assert_eq!(model_endpoint_parts("gpt-4o"), None);
    }

    #[test]
    fn recognizes_openrouter_urls() {
        assert!(is_openrouter_url("https://openrouter.ai/api"));
        assert!(is_openrouter_url("https://openrouter.ai/api/v1"));
        assert!(!is_openrouter_url("https://api.openai.com"));
        assert!(!is_openrouter_url("https://proxy.example.com/api"));
    }
}
