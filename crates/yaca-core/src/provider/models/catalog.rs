//! What the public catalogs know about a model (§10).
//!
//! A provider's own `/v1/models` has the last word on what it serves, but the
//! bare OpenAI shape carries ids and nothing else. Two public lists fill the
//! gap and supply lifecycle/ranking metadata for smart auto-enable:
//!
//! - **models.dev** keeps one entry per provider, with the address it serves
//!   (`super::models_dev`), plus `family`, `release_date`, `last_updated`,
//!   `status`, and `canonical_model_id`.
//! - **OpenRouter's** `/api/v1/models` (public, no API key required) lists
//!   hundreds of models with limits, prices, `aliasTarget`, `canonical_slug`,
//!   `created`, `expiration_date`, `architecture.output_modalities`, and
//!   `benchmarks.intelligence_index`.
//!
//! Enrichment only fills what the provider left unsaid, and records per-field
//! provenance (`provider_api` vs `catalog_exact` vs `catalog_inferred`) so the
//! UI can distinguish verified official provider data from inferred catalog
//! estimates on unofficial proxies/aggregators.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{models_dev, price::per_million};
use crate::provider::registry::{is_official_url, ProviderSpec};
use crate::usage::{
    CatalogSource, ContextSource, FieldSource, ModelFacts, ModelFieldSources, ModelInfo, Pricing,
};

/// OpenRouter's own list. Public: it needs no key.
const OPENROUTER_MODELS_URL: &str = "https://openrouter.ai/api/v1/models";

/// Cache TTL for public catalogs so repeated refreshes or auto-pick runs stay fast.
const CATALOG_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

/// First-party provider keys in `models.dev`, preferred over aggregator branches
/// when indexing models globally for unofficial proxies.
const FIRST_PARTY_MODELS_DEV_PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "google",
    "deepseek",
    "xai",
    "mistral",
    "qwen",
    "alibaba",
    "moonshotai",
    "zhipuai",
    "zai",
    "meta",
    "cohere",
    "minimax",
    "xiaomi",
];

fn catalog_cache() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Seeds the in-memory OpenRouter catalog cache directly from an already-fetched
/// OpenRouter `/api/v1/models` response so discovery/auto-pick reuse it without a
/// redundant second network request.
pub(crate) fn seed_openrouter_cache(page: &Value) {
    if page["data"].is_array() {
        if let Ok(mut guard) = catalog_cache().lock() {
            guard.insert(
                OPENROUTER_MODELS_URL.to_string(),
                (Instant::now(), page.clone()),
            );
        }
    }
}

/// Lifecycle, family, and ranking signals combined from OpenRouter and `models.dev`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatalogSignals {
    pub matched_catalog: bool,
    pub lab: Option<String>,
    pub family: Option<String>,
    pub release_date: Option<String>,
    pub last_updated: Option<String>,
    pub status: Option<String>,
    pub canonical_model_id: Option<String>,
    pub canonical_slug: Option<String>,
    pub created: Option<u64>,
    pub expiration_date: Option<String>,
    pub output_modalities: Option<Vec<String>>,
    pub coding_agent_index: Option<f64>,
    pub intelligence_index: Option<f64>,
    pub is_open_weight: Option<bool>,
    pub is_alias_target: bool,
}

impl CatalogSignals {
    fn merge_from(&mut self, other: &CatalogSignals) {
        self.matched_catalog |= other.matched_catalog;
        if self.lab.is_none() {
            self.lab.clone_from(&other.lab);
        }
        if self.family.is_none() {
            self.family.clone_from(&other.family);
        }
        if self.release_date.is_none() {
            self.release_date.clone_from(&other.release_date);
        }
        if self.last_updated.is_none() {
            self.last_updated.clone_from(&other.last_updated);
        }
        if self.status.is_none() {
            self.status.clone_from(&other.status);
        }
        if self.canonical_model_id.is_none() {
            self.canonical_model_id
                .clone_from(&other.canonical_model_id);
        }
        if self.canonical_slug.is_none() {
            self.canonical_slug.clone_from(&other.canonical_slug);
        }
        if self.created.is_none() {
            self.created = other.created;
        }
        if self.expiration_date.is_none() {
            self.expiration_date.clone_from(&other.expiration_date);
        }
        if self.output_modalities.is_none() {
            self.output_modalities.clone_from(&other.output_modalities);
        }
        if self.coding_agent_index.is_none() {
            self.coding_agent_index = other.coding_agent_index;
        }
        if self.intelligence_index.is_none() {
            self.intelligence_index = other.intelligence_index;
        }
        if self.is_open_weight.is_none() {
            self.is_open_weight = other.is_open_weight;
        }
        self.is_alias_target |= other.is_alias_target;
    }
}

#[derive(Debug, Clone, Default)]
struct SourcedFacts {
    facts: ModelFacts,
    sources: ModelFieldSources,
}

impl SourcedFacts {
    fn from_catalog(facts: ModelFacts, source: FieldSource) -> Self {
        let sources = ModelFieldSources {
            context: facts.context_max.map(|_| source),
            max_output: facts.max_output.map(|_| source),
            input_price: facts
                .input_price
                .or(facts.pricing.map(|p| p.input))
                .map(|_| source),
            output_price: facts
                .output_price
                .or(facts.pricing.map(|p| p.output))
                .map(|_| source),
            cache_read: facts.cache_read.map(|_| source),
            cache_write: facts.cache_write.map(|_| source),
            reasoning: (facts.reasoning.is_some() || facts.supports_effort.is_some())
                .then_some(source),
        };
        Self { facts, sources }
    }

    fn fill_missing(&mut self, other: &SourcedFacts) {
        if self.facts.context_max.is_none() && other.facts.context_max.is_some() {
            self.sources.context = other.sources.context;
        }
        if self.facts.max_output.is_none() && other.facts.max_output.is_some() {
            self.sources.max_output = other.sources.max_output;
        }
        if self.facts.input_price.is_none()
            && self.facts.pricing.is_none()
            && (other.facts.input_price.is_some() || other.facts.pricing.is_some())
        {
            self.sources.input_price = other.sources.input_price;
        }
        if self.facts.output_price.is_none()
            && self.facts.pricing.is_none()
            && (other.facts.output_price.is_some() || other.facts.pricing.is_some())
        {
            self.sources.output_price = other.sources.output_price;
        }
        if self.facts.cache_read.is_none() && other.facts.cache_read.is_some() {
            self.sources.cache_read = other.sources.cache_read;
        }
        if self.facts.cache_write.is_none() && other.facts.cache_write.is_some() {
            self.sources.cache_write = other.sources.cache_write;
        }
        let had_complete_reasoning = self
            .facts
            .reasoning
            .as_ref()
            .is_some_and(|r| r.supported_efforts.is_some())
            || (self.facts.reasoning.is_none() && self.facts.supports_effort.is_some());
        if !had_complete_reasoning
            && (other.facts.reasoning.is_some() || other.facts.supports_effort.is_some())
        {
            self.sources.reasoning = other.sources.reasoning;
        }
        self.facts.fill_missing(&other.facts);
    }
}

/// What the catalogs say, indexed by model id.
///
/// Both a full id (`deepseek/deepseek-chat`) and its last segment
/// (`deepseek-chat`) are keys, because a gateway lists the second while the
/// catalog lists the first.
#[derive(Debug, Default)]
pub struct Catalog {
    by_id: HashMap<String, SourcedFacts>,
    details: HashMap<String, Value>,
    signals: HashMap<String, CatalogSignals>,
    alias_targets: HashSet<String>,
    pub matched_exact_provider: bool,
}

/// Normalizes dots between digits to hyphens (`claude-opus-5.5` -> `claude-opus-5-5`)
/// so OpenRouter and `models.dev` entries for the same model merge cleanly.
fn normalize_version_separators(key: &str) -> String {
    let bytes = key.as_bytes();
    let mut out = String::with_capacity(key.len());
    for (i, ch) in key.char_indices() {
        if ch == '.'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

fn lookup_keys(id: &str) -> Vec<String> {
    let key = id.trim().to_lowercase();
    if key.is_empty() {
        return Vec::new();
    }
    let mut keys = Vec::with_capacity(4);
    let mut push = |k: String| {
        if !k.is_empty() && !keys.contains(&k) {
            keys.push(k);
        }
    };
    let norm = normalize_version_separators(&key);
    push(key.clone());
    push(norm.clone());
    if let Some((_, short)) = key.rsplit_once('/') {
        push(short.to_string());
    }
    if let Some((_, short)) = norm.rsplit_once('/') {
        push(short.to_string());
    }
    keys
}

impl Catalog {
    fn insert(&mut self, id: &str, facts: ModelFacts, source: FieldSource) {
        if facts.is_empty() {
            return;
        }
        let keys = lookup_keys(id);
        if keys.is_empty() {
            return;
        }
        let sourced = SourcedFacts::from_catalog(facts, source);
        for k in keys {
            self.merge(&k, &sourced);
        }
    }

    fn merge(&mut self, key: &str, sourced: &SourcedFacts) {
        match self.by_id.entry(key.to_string()) {
            Entry::Occupied(mut kept) => kept.get_mut().fill_missing(sourced),
            Entry::Vacant(free) => {
                free.insert(sourced.clone());
            }
        }
    }

    fn get(&self, id: &str) -> Option<&SourcedFacts> {
        for k in lookup_keys(id) {
            if let Some(found) = self.by_id.get(&k) {
                return Some(found);
            }
        }
        None
    }

    fn insert_details(&mut self, id: &str, details: Value) {
        for k in lookup_keys(id) {
            self.details.entry(k).or_insert_with(|| details.clone());
        }
    }

    fn insert_signals(&mut self, id: &str, signals: CatalogSignals) {
        for k in lookup_keys(id) {
            self.merge_signals(&k, &signals);
        }
    }

    fn merge_signals(&mut self, key: &str, signals: &CatalogSignals) {
        match self.signals.entry(key.to_string()) {
            Entry::Occupied(mut kept) => kept.get_mut().merge_from(signals),
            Entry::Vacant(free) => {
                free.insert(signals.clone());
            }
        }
    }

    fn mark_alias_target(&mut self, target: &str) {
        for k in lookup_keys(target) {
            self.alias_targets.insert(k);
        }
    }

    pub fn signals_for(&self, id: &str) -> Option<CatalogSignals> {
        let keys = lookup_keys(id);
        let mut out: Option<CatalogSignals> = None;
        for k in &keys {
            if let Some(found) = self.signals.get(k) {
                match &mut out {
                    Some(existing) => existing.merge_from(found),
                    None => out = Some(found.clone()),
                }
            }
        }
        let is_target = keys.iter().any(|k| self.alias_targets.contains(k))
            || out
                .as_ref()
                .and_then(|s| s.canonical_slug.as_deref())
                .is_some_and(|slug| lookup_keys(slug).iter().any(|k| self.alias_targets.contains(k)));
        if is_target {
            out.get_or_insert_with(CatalogSignals::default).is_alias_target = true;
        }
        out
    }
}

/// Fetches public catalogs (using the in-memory TTL cache) and indexes them for
/// `spec`, distinguishing official/exact matches from inferred lookups.
///
/// OpenRouter is the primary catalog (fast ~1 MB JSON with live `created`,
/// `benchmarks.artificial_analysis`, `aliasTarget`, and pricing/limits).
/// `models.dev` (~7 MB) is only fetched as a fallback when OpenRouter is
/// unreachable or blocked on the user's network.
pub async fn load_for_provider(client: &reqwest::Client, spec: &ProviderSpec) -> Catalog {
    let mut catalog = Catalog::default();
    let official_preset = is_official_url(&spec.base_url);
    let catalog_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| client.clone());

    if let Some(page) = get_cached(&catalog_client, OPENROUTER_MODELS_URL).await {
        if crate::provider::openrouter::is_openrouter_url(&spec.base_url) {
            catalog.matched_exact_provider = true;
        }
        let or_source = if official_preset || catalog.matched_exact_provider {
            FieldSource::CatalogExact {
                catalog: CatalogSource::OpenRouter,
            }
        } else {
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            }
        };
        absorb_openrouter(&mut catalog, &page, or_source);
        return catalog;
    }

    tracing::warn!(
        "OpenRouter public catalog unavailable; falling back to models.dev for provider «{}»",
        spec.id
    );

    if let Some(dev_json) = get_cached(&catalog_client, models_dev::URL).await {
        let exact_branch = models_dev::provider_by_url(&dev_json, &spec.base_url);
        let fallback_branch = if exact_branch.is_none() && official_preset {
            dev_json
                .as_object()
                .and_then(|o| o.get(&spec.id.to_lowercase()))
                .map(|v| (spec.id.as_str(), v))
        } else {
            None
        };

        if let Some((provider_key, entry)) = exact_branch.or(fallback_branch) {
            catalog.matched_exact_provider = true;
            absorb_models_dev_provider(
                &mut catalog,
                provider_key,
                entry,
                FieldSource::CatalogExact {
                    catalog: CatalogSource::ModelsDev,
                },
            );
        }

        let global_source = if official_preset || catalog.matched_exact_provider {
            FieldSource::CatalogExact {
                catalog: CatalogSource::ModelsDev,
            }
        } else {
            FieldSource::CatalogInferred {
                catalog: CatalogSource::ModelsDev,
            }
        };
        absorb_models_dev_global(&mut catalog, &dev_json, global_source);
    }

    catalog
}

/// Fills in what `models` leave unsaid, from whatever catalog knows the model,
/// and returns the populated [`Catalog`] for downstream auto-enable selection.
pub async fn enrich(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    models: &mut [ModelInfo],
) -> Catalog {
    let catalog = load_for_provider(client, spec).await;
    apply(&catalog, models);
    catalog
}

fn absorb_models_dev_provider(
    catalog: &mut Catalog,
    provider_key: &str,
    entry: &Value,
    source: FieldSource,
) {
    let Some(models) = entry.get("models").and_then(Value::as_object) else {
        return;
    };
    for (key, model) in models {
        let id = model["id"].as_str().unwrap_or(key);
        catalog.insert(id, models_dev::facts(model), source);
        catalog.insert_details(
            id,
            serde_json::json!({
                "supported_parameters": model["tool_call"].as_bool().map(|tools| {
                    if tools { vec!["tools"] } else { vec![] }
                }),
                "architecture": { "input_modalities": model["modalities"]["input"] }
            }),
        );
        let sig = models_dev::signals(provider_key, model);
        let lab = normalize_models_dev_lab(&sig.provider_key, id);
        let catalog_sig = CatalogSignals {
            matched_catalog: true,
            lab,
            family: sig.family,
            release_date: sig.release_date,
            last_updated: sig.last_updated,
            status: sig.status,
            canonical_model_id: sig.canonical_model_id.clone(),
            output_modalities: sig.output_modalities,
            ..CatalogSignals::default()
        };
        catalog.insert_signals(id, catalog_sig.clone());
        if let Some(canonical) = &sig.canonical_model_id {
            catalog.insert_signals(canonical, catalog_sig);
        }
    }
}

pub(super) fn absorb_models_dev_global(catalog: &mut Catalog, dev: &Value, source: FieldSource) {
    let Some(providers) = dev.as_object() else {
        return;
    };
    // First-party providers first so their pricing/limits/family win over resellers.
    for key in FIRST_PARTY_MODELS_DEV_PROVIDERS {
        if let Some(entry) = providers.get(*key) {
            absorb_models_dev_provider(catalog, key, entry, source);
        }
    }
    for (key, entry) in providers {
        if FIRST_PARTY_MODELS_DEV_PROVIDERS.contains(&key.as_str()) {
            continue;
        }
        absorb_models_dev_provider(catalog, key, entry, source);
    }
}

fn normalize_models_dev_lab(provider_key: &str, model_id: &str) -> Option<String> {
    if let Some((prefix, _)) = model_id.split_once('/') {
        if !prefix.is_empty() {
            return Some(prefix.to_ascii_lowercase());
        }
    }
    match provider_key {
        "openrouter" | "togetherai" | "fireworks-ai" | "deepinfra" | "groq" | "vercel"
        | "cloudflare-workers-ai" | "github-models" | "azure" | "amazon-bedrock"
        | "google-vertex" | "google-vertex-anthropic" => None,
        other if !other.is_empty() => Some(other.to_ascii_lowercase()),
        _ => None,
    }
}

/// Only silence may be filled by a catalog. A stated zero price or an output
/// limit equal to our fallback is still a statement and must survive.
pub(crate) fn apply(catalog: &Catalog, models: &mut [ModelInfo]) {
    for model in models.iter_mut() {
        if model.by_hand {
            continue;
        }
        let Some(other) = catalog.get(&model.id) else {
            continue;
        };
        let mut facts = ModelFacts::of(model);
        let mut sources = model.field_sources.clone().unwrap_or_default();

        // Fill missing facts and record the exact catalog source for each newly filled field.
        if facts.context_max.is_none() {
            if let Some(ctx) = other.facts.context_max {
                facts.context_max = Some(ctx);
                sources.context = other.sources.context;
            }
        }
        if facts.max_output.is_none() {
            if let Some(out) = other.facts.max_output {
                facts.max_output = Some(out);
                sources.max_output = other.sources.max_output;
            }
        }
        let had_input = facts.input_price.is_some() || facts.pricing.is_some();
        let had_output = facts.output_price.is_some() || facts.pricing.is_some();
        if !had_input {
            if let Some(inp) = other.facts.input_price.or(other.facts.pricing.map(|p| p.input)) {
                facts.input_price = Some(inp);
                sources.input_price = other.sources.input_price;
            }
        }
        if !had_output {
            if let Some(outp) = other
                .facts
                .output_price
                .or(other.facts.pricing.map(|p| p.output))
            {
                facts.output_price = Some(outp);
                sources.output_price = other.sources.output_price;
            }
        }
        if facts.pricing.is_none() {
            if let (Some(i), Some(o)) = (facts.input_price, facts.output_price) {
                facts.pricing = Some(Pricing::new(i, o));
            } else if let Some(p) = other.facts.pricing {
                facts.pricing = Some(p);
                if sources.input_price.is_none() {
                    sources.input_price = other.sources.input_price;
                }
                if sources.output_price.is_none() {
                    sources.output_price = other.sources.output_price;
                }
            }
        }
        if facts.cache_read.is_none() {
            if let Some(cr) = other.facts.cache_read {
                facts.cache_read = Some(cr);
                sources.cache_read = other.sources.cache_read;
            }
        }
        if facts.cache_write.is_none() {
            if let Some(cw) = other.facts.cache_write {
                facts.cache_write = Some(cw);
                sources.cache_write = other.sources.cache_write;
            }
        }
        let had_reasoning = facts
            .reasoning
            .as_ref()
            .is_some_and(|r| r.supported_efforts.is_some())
            || (facts.reasoning.is_none() && facts.supports_effort.is_some());
        if !had_reasoning
            && (other.facts.reasoning.is_some() || other.facts.supports_effort.is_some())
        {
            sources.reasoning = other.sources.reasoning;
        }
        facts.fill_missing(&other.facts);

        if let Some(context) = facts.context_max {
            model.context_max = context;
            if model.context_source == ContextSource::DefaultGuess {
                model.context_source = ContextSource::ProviderReported;
            }
        }
        if let Some(output) = facts.max_output {
            model.max_output = output;
        }
        if let Some(pricing) = facts.pricing {
            model.pricing = pricing;
        }
        if let Some(input) = facts.input_price {
            model.pricing.input = input;
        }
        if let Some(output) = facts.output_price {
            model.pricing.output = output;
        }
        if let Some(effort) = facts.supports_effort {
            model.supports_effort = effort;
        }
        model.reasoning = facts.reasoning.clone();
        if let Some(levels) = model
            .reasoning
            .as_ref()
            .and_then(|caps| caps.supported_efforts.as_ref())
        {
            model.supports_effort = facts.supports_effort != Some(false) && !levels.is_empty();
        }
        model.cache_read = facts.cache_read;
        model.cache_write = facts.cache_write;
        model.fetched = Some(facts);
        if !sources.is_empty() {
            model.field_sources = Some(sources);
        }
        let details = lookup_keys(&model.id)
            .into_iter()
            .find_map(|k| catalog.details.get(&k));
        if let Some(details) = details {
            let strings = |value: &Value| {
                value.as_array().map(|items| {
                    items
                        .iter()
                        .filter_map(|i| i.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
            };
            if model.supported_parameters.is_none() {
                model.supported_parameters = strings(&details["supported_parameters"]);
            }
            if model.input_modalities.is_none() {
                model.input_modalities = strings(&details["architecture"]["input_modalities"]);
                if let Some(inputs) = &model.input_modalities {
                    model.supports_images = inputs.iter().any(|i| i == "image");
                }
            }
            if model.expiration_date.is_none() {
                model.expiration_date = details["expiration_date"].as_str().map(str::to_string);
            }
        }
    }
}

pub(crate) fn absorb_openrouter(catalog: &mut Catalog, page: &Value, source: FieldSource) {
    let Some(models) = page["data"].as_array() else {
        return;
    };
    for model in models {
        let Some(id) = model["id"].as_str() else {
            continue;
        };
        let pricing = &model["pricing"];
        catalog.insert_details(id, model.clone());
        let accepted = model["supported_parameters"].as_array();
        let reasoning = super::reasoning::openrouter(&model["reasoning"]);
        let supports_effort = reasoning
            .as_ref()
            .and_then(|caps| {
                caps.supported_efforts
                    .as_ref()
                    .map(|levels| !levels.is_empty())
            })
            .or_else(|| {
                accepted.map(|parameters| {
                    parameters
                        .iter()
                        .any(|p| matches!(p.as_str(), Some("reasoning") | Some("reasoning_effort")))
                })
            });

        // Track `-latest` / `aliasTarget` redirects (OpenRouter returns `{ "slug": "..." }`).
        if let Some(target) = model["aliasTarget"]["slug"]
            .as_str()
            .or_else(|| model["aliasTarget"].as_str())
            .or_else(|| model["alias_target"]["slug"].as_str())
            .or_else(|| model["alias_target"].as_str())
        {
            catalog.mark_alias_target(target);
        }
        let canonical_slug = model["canonical_slug"].as_str().map(str::to_string);
        if (id.ends_with("-latest") || id.ends_with(":latest"))
            && canonical_slug.as_deref().is_some_and(|s| s != id)
        {
            if let Some(slug) = &canonical_slug {
                catalog.mark_alias_target(slug);
            }
        }

        let output_modalities = model["architecture"]["output_modalities"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect::<Vec<_>>()
            });
        let aa = &model["benchmarks"]["artificial_analysis"];
        let coding_agent_index = aa["coding_agent_index"]
            .as_f64()
            .or_else(|| model["benchmarks"]["coding_agent_index"].as_f64());
        let intelligence_index = aa["intelligence_index"]
            .as_f64()
            .or_else(|| model["benchmarks"]["intelligence_index"].as_f64());
        let is_open_weight = model["is_open_weight"].as_bool();
        let lab = id
            .split_once('/')
            .map(|(prefix, _)| prefix.to_ascii_lowercase());

        catalog.insert_signals(
            id,
            CatalogSignals {
                matched_catalog: true,
                lab,
                canonical_slug: canonical_slug.clone(),
                created: model["created"].as_u64(),
                expiration_date: model["expiration_date"].as_str().map(str::to_string),
                output_modalities,
                coding_agent_index,
                intelligence_index,
                is_open_weight,
                ..CatalogSignals::default()
            },
        );
        if let Some(slug) = &canonical_slug {
            if slug != id {
                catalog.insert_signals(
                    slug,
                    CatalogSignals {
                        matched_catalog: true,
                        canonical_slug: Some(slug.clone()),
                        created: model["created"].as_u64(),
                        expiration_date: model["expiration_date"].as_str().map(str::to_string),
                        coding_agent_index,
                        intelligence_index,
                        is_open_weight,
                        ..CatalogSignals::default()
                    },
                );
            }
        }

        catalog.insert(
            id,
            ModelFacts {
                reasoning,
                context_max: u32_of(&model["context_length"]),
                max_output: u32_of(&model["top_provider"]["max_completion_tokens"]),
                pricing: match (
                    per_million(pricing["prompt"].as_str()),
                    per_million(pricing["completion"].as_str()),
                ) {
                    (Some(input), Some(output)) => Some(Pricing::new(input, output)),
                    _ => None,
                },
                cache_read: per_million(pricing["input_cache_read"].as_str()),
                cache_write: per_million(pricing["input_cache_write"].as_str()),
                input_price: per_million(pricing["prompt"].as_str()),
                output_price: per_million(pricing["completion"].as_str()),
                supports_effort,
                decision: None,
            },
            source,
        );
    }
}

/// A JSON number as a token count. `None` for anything that is not one — both
/// catalogs put `null` where a number is not known.
fn u32_of(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

async fn get_cached(client: &reqwest::Client, url: &str) -> Option<Value> {
    if let Ok(guard) = catalog_cache().lock() {
        if let Some((fetched_at, value)) = guard.get(url) {
            if fetched_at.elapsed() < CATALOG_CACHE_TTL {
                return Some(value.clone());
            }
        }
    }
    let fresh = get(client, url).await?;
    if let Ok(mut guard) = catalog_cache().lock() {
        guard.insert(url.to_string(), (Instant::now(), fresh.clone()));
    }
    Some(fresh)
}

async fn get(client: &reqwest::Client, url: &str) -> Option<Value> {
    let resp = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0 (compatible; Yaca/1.0)")
        .send()
        .await
        .map_err(|e| tracing::warn!("catalog {url} could not be reached: {e}"))
        .ok()?;
    if !resp.status().is_success() {
        tracing::warn!("catalog {url} answered HTTP {}", resp.status());
        return None;
    }
    resp.json::<Value>()
        .await
        .map_err(|e| tracing::warn!("catalog {url} could not be read: {e}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{unknown_model, MetadataField};

    fn info(id: &str) -> ModelInfo {
        unknown_model(id)
    }

    #[test]
    fn dollars_per_token_become_exact_dollars_per_million() {
        assert_eq!(per_million(Some("0.00000015")), Some(0.15));
        assert_eq!(per_million(Some("0.0000006")), Some(0.6));
        assert_eq!(per_million(Some("0.000003")), Some(3.0));
        assert_eq!(per_million(Some("0.5")), Some(500_000.0));
        assert_eq!(per_million(Some("0")), Some(0.0));
        assert_eq!(per_million(Some("-1")), Some(-1.0));
        assert_eq!(per_million(None), None);
    }

    #[test]
    fn a_catalog_fills_the_gaps_and_leaves_the_answers_alone() {
        let mut models = vec![
            info("deepseek-flash"),
            ModelInfo {
                context_max: 64_000,
                context_source: ContextSource::ProviderReported,
                pricing: Pricing::new(1.0, 2.0),
                max_output: 4_096,
                field_sources: Some(ModelFieldSources {
                    context: Some(FieldSource::ProviderApi),
                    max_output: Some(FieldSource::ProviderApi),
                    input_price: Some(FieldSource::ProviderApi),
                    output_price: Some(FieldSource::ProviderApi),
                    ..Default::default()
                }),
                ..info("deepseek-v4-pro")
            },
        ];
        let mut catalog = Catalog::default();
        let inferred = FieldSource::CatalogInferred {
            catalog: CatalogSource::ModelsDev,
        };
        catalog.insert(
            "deepseek/deepseek-flash",
            ModelFacts {
                context_max: Some(1_048_576),
                max_output: Some(393_216),
                pricing: Some(Pricing::new(0.15, 0.6)),
                supports_effort: Some(true),
                ..ModelFacts::default()
            },
            inferred,
        );
        catalog.insert(
            "deepseek/deepseek-v4-pro",
            ModelFacts {
                context_max: Some(1_000_000),
                max_output: Some(64_000),
                pricing: Some(Pricing::new(9.0, 9.0)),
                supports_effort: Some(true),
                ..ModelFacts::default()
            },
            inferred,
        );

        apply(&catalog, &mut models);

        assert_eq!(models[0].context_max, 1_048_576);
        assert_eq!(models[0].max_output, 393_216);
        assert_eq!(models[0].pricing.input, 0.15);
        assert_eq!(models[0].pricing.output, 0.6);
        assert_eq!(models[0].context_source, ContextSource::ProviderReported);
        assert!(models[0].supports_effort);
        assert_eq!(
            models[0].effective_field_source(MetadataField::InputPrice),
            inferred
        );

        assert_eq!(models[1].context_max, 64_000);
        assert_eq!(models[1].max_output, 4_096);
        assert_eq!(models[1].pricing.input, 1.0);
        assert_eq!(
            models[1].effective_field_source(MetadataField::InputPrice),
            FieldSource::ProviderApi
        );
    }

    #[test]
    fn provenance_priority_manual_over_provider_api_over_catalog_exact_over_inferred() {
        let mut model = info("claude-opus-4-6");
        model.context_max = 200_000;
        model.context_source = ContextSource::ProviderReported;
        model.field_sources = Some(ModelFieldSources {
            context: Some(FieldSource::ProviderApi),
            ..Default::default()
        });
        model.fetched = Some(ModelFacts {
            context_max: Some(200_000),
            ..Default::default()
        });

        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::json!({
                "data": [{
                    "id": "anthropic/claude-opus-4-6",
                    "context_length": 1000000,
                    "top_provider": { "max_completion_tokens": 64000 },
                    "pricing": { "prompt": "0.000005", "completion": "0.000025" }
                }]
            }),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut list = vec![model];
        apply(&catalog, &mut list);
        let m = &mut list[0];

        assert_eq!(
            m.effective_field_source(MetadataField::Context),
            FieldSource::ProviderApi
        );
        assert_eq!(
            m.effective_field_source(MetadataField::MaxOutput),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter
            }
        );
        assert_eq!(
            m.effective_field_source(MetadataField::InputPrice),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter
            }
        );

        // Manual override beats catalog_inferred and provider_api.
        m.overrides = Some(ModelFacts {
            input_price: Some(6.0),
            ..Default::default()
        });
        m.apply_overrides();
        assert_eq!(
            m.effective_field_source(MetadataField::InputPrice),
            FieldSource::Manual
        );
        assert_eq!(
            m.effective_field_source(MetadataField::OutputPrice),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter
            }
        );
    }

    #[test]
    fn official_provider_gets_catalog_exact_while_custom_proxy_gets_inferred() {
        let dev = serde_json::json!({
            "anthropic": {
                "id": "anthropic",
                "api": "https://api.anthropic.com",
                "models": {
                    "claude-sonnet-4-6": {
                        "id": "claude-sonnet-4-6",
                        "family": "claude-sonnet",
                        "release_date": "2026-02-17",
                        "limit": { "context": 200000, "output": 64000 },
                        "cost": { "input": 3.0, "output": 15.0 }
                    }
                }
            }
        });

        let mut exact_cat = Catalog::default();
        let (key, entry) = models_dev::provider_by_url(&dev, "https://api.anthropic.com").unwrap();
        absorb_models_dev_provider(
            &mut exact_cat,
            key,
            entry,
            FieldSource::CatalogExact {
                catalog: CatalogSource::ModelsDev,
            },
        );
        let mut official_models = vec![info("claude-sonnet-4-6")];
        official_models[0].fetched = Some(ModelFacts::default());
        apply(&exact_cat, &mut official_models);
        assert_eq!(
            official_models[0].effective_field_source(MetadataField::InputPrice),
            FieldSource::CatalogExact {
                catalog: CatalogSource::ModelsDev
            }
        );

        let mut inferred_cat = Catalog::default();
        assert!(models_dev::provider_by_url(&dev, "https://api.tokenator.example/v1").is_none());
        absorb_models_dev_global(
            &mut inferred_cat,
            &dev,
            FieldSource::CatalogInferred {
                catalog: CatalogSource::ModelsDev,
            },
        );
        let mut proxy_models = vec![info("claude-sonnet-4-6")];
        proxy_models[0].fetched = Some(ModelFacts::default());
        apply(&inferred_cat, &mut proxy_models);
        assert_eq!(
            proxy_models[0].effective_field_source(MetadataField::InputPrice),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::ModelsDev
            }
        );
    }

    #[test]
    fn a_hand_edit_is_never_touched_by_a_catalog() {
        let mut model = info("deepseek-flash");
        model.by_hand = true;
        model.context_max = 512_000;
        let mut models = vec![model];

        let mut catalog = Catalog::default();
        catalog.insert(
            "deepseek-flash",
            ModelFacts {
                context_max: Some(1_048_576),
                ..ModelFacts::default()
            },
            FieldSource::CatalogInferred {
                catalog: CatalogSource::ModelsDev,
            },
        );

        apply(&catalog, &mut models);
        assert_eq!(models[0].context_max, 512_000);
        assert_eq!(
            models[0].effective_field_source(MetadataField::Context),
            FieldSource::Manual
        );
    }

    #[test]
    fn a_price_set_by_hand_survives_the_catalog() {
        let mut model = info("m");
        model.pricing_by_hand = true;
        model.pricing = Pricing::new(3.0, 12.0);
        let mut models = vec![model];

        let mut catalog = Catalog::default();
        catalog.insert(
            "m",
            ModelFacts {
                pricing: Some(Pricing::new(1.0, 2.0)),
                ..ModelFacts::default()
            },
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        apply(&catalog, &mut models);
        assert_eq!(models[0].pricing.input, 3.0);
        assert_eq!(
            models[0].effective_field_source(MetadataField::InputPrice),
            FieldSource::Manual
        );
    }

    #[test]
    fn a_model_only_one_catalog_knows_is_still_filled_in() {
        let model = info("mystery-model");
        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::from_str(
                r#"{"data":[{"id":"vendor/mystery-model","context_length":200000,
                     "top_provider":{"max_completion_tokens":8000},
                     "pricing":{"prompt":"0.000001","completion":"0.000002"},
                     "supported_parameters":["tools","reasoning"]}]}"#,
            )
            .unwrap(),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut models = vec![model];
        apply(&catalog, &mut models);
        assert_eq!(models[0].context_max, 200_000);
        assert_eq!(models[0].max_output, 8_000);
        assert_eq!(models[0].pricing.input, 1.0);
        assert_eq!(models[0].pricing.output, 2.0);
        assert!(models[0].supports_effort);
    }

    #[test]
    fn catalog_enrichment_preserves_detected_local_context_source() {
        let mut model = info("mystery-model");
        model.context_max = 32_768;
        model.context_source = ContextSource::DetectedAllocated;

        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::from_str(
                r#"{"data":[{"id":"vendor/mystery-model","context_length":200000}]}"#,
            )
            .unwrap(),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut models = vec![model];
        apply(&catalog, &mut models);
        assert_eq!(models[0].context_max, 32_768);
        assert_eq!(models[0].context_source, ContextSource::DetectedAllocated);
    }

    #[test]
    fn openrouter_alias_target_and_benchmarks_are_captured_in_signals() {
        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::json!({
                "data": [
                    {
                        "id": "anthropic/claude-sonnet-latest",
                        "aliasTarget": "anthropic/claude-sonnet-4-6",
                        "canonical_slug": "anthropic/claude-sonnet-4-6"
                    },
                    {
                        "id": "anthropic/claude-sonnet-4-6",
                        "created": 1771286400,
                        "architecture": { "output_modalities": ["text"] },
                        "benchmarks": { "intelligence_index": 74.5 }
                    }
                ]
            }),
            FieldSource::CatalogExact {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let sig = catalog.signals_for("claude-sonnet-4-6").unwrap();
        assert!(sig.is_alias_target);
        assert_eq!(sig.created, Some(1771286400));
        assert_eq!(sig.intelligence_index, Some(74.5));
        assert_eq!(sig.output_modalities, Some(vec!["text".to_string()]));
    }
}
