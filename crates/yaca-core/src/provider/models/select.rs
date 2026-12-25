//! Smart auto-enable selection for discovered provider models.
//!
//! Replaces the old "enable the first 8 rows" heuristic with a deterministic
//! pipeline:
//! 1. **Hard filter** non-chat, decision, deprecated/expired, wrapper/variant,
//!    redundant dated-snapshot, and completely unmatched models (keeping them
//!    in the provider list with `enabled = false` for manual opt-in).
//! 2. **Deduplicate** candidates by `(lab, family)`, keeping only the single
//!    most current version (`aliasTarget` > `release_date` > `created` > semver).
//! 3. **Quota** selection automatically by provider shape:
//!    - Mono-provider (1–2 unique labs): 1 latest model per active family.
//!    - Aggregator (3+ unique labs): budget of up to 15 models — 2–3 key
//!      families for each core lab (Anthropic, OpenAI, Google; <= 8 total)
//!      plus at most 1 newest/highest-ranked model per other lab.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use super::catalog::{Catalog, CatalogSignals};
use crate::provider::registry::Protocol;
use crate::usage::ModelInfo;

const AGGREGATOR_BUDGET: usize = 15;
const CORE_TOTAL_CAP: usize = 9;
const CORE_PER_LAB_CAP: usize = 3;
const FRESH_MONTHS_WINDOW: i32 = 9;
const CORE_FRESH_MONTHS_WINDOW: i32 = 6;

const CORE_LABS: &[&str] = &["anthropic", "openai", "google"];
const PRIORITY_OTHER_LABS: &[&str] = &[
    "deepseek",
    "qwen",
    "xai",
    "mistral",
    "moonshot",
    "zai",
    "minimax",
    "amazon",
    "meta",
];

const PROXY_PREFIXES: &[&str] = &["cursor-", "windsurf-", "cline-", "free-"];
const VARIANT_SUFFIXES: &[&str] = &[
    "[1m]",
    ":free",
    ":thinking",
    ":extended",
    ":tee",
    ":batch",
    ":exacto",
    ":nitro",
    ":floor",
    ":online",
    ":beta",
];

const NON_CHAT_PATTERNS: &[&str] = &[
    "embed",
    "bge-",
    "e5-",
    "tts",
    "whisper",
    "transcribe",
    "speech",
    "dall-e",
    "imagen",
    "nano-banana",
    "lyria",
    "-image",
    "image-preview",
    "music",
    "audio-preview",
    "flux",
    "stable-diffusion",
    "sdxl",
    "midjourney",
    "sora",
    "veo",
    "kling",
    "runway",
    "recraft",
    "ideogram",
    "rerank",
    "moderation",
    "llama-guard",
    "shieldgemma",
    "safeguard",
    "realtime-audio",
];

/// Applies smart auto-enable selection in place on `models`.
///
/// Always stamps `decision = true` on detected Decision models (unless
/// manually overridden to `false`). For `Protocol::Decision` providers, all
/// non-deprecated models stay enabled for the Decision picker.
pub fn apply_smart_selection(models: &mut [ModelInfo], catalog: &Catalog, protocol: Protocol) {
    let today = current_utc_date();
    apply_smart_selection_at(models, catalog, protocol, &today);
}

pub(crate) fn apply_smart_selection_at(
    models: &mut [ModelInfo],
    catalog: &Catalog,
    protocol: Protocol,
    today: &str,
) {
    if models.is_empty() {
        return;
    }

    // 1. Stamp Decision flag on detected decision models (respecting manual override).
    for model in models.iter_mut() {
        let manual_decision = model.overrides.as_ref().and_then(|o| o.decision);
        if protocol.is_decision() || is_decision_candidate(model) {
            if manual_decision != Some(false) {
                model.decision = true;
            }
            if let Some(facts) = &mut model.fetched {
                facts.decision = Some(true);
            }
        }
    }

    if protocol.is_decision() {
        for model in models.iter_mut() {
            let sig = catalog.signals_for(&model.id);
            model.enabled = !is_deprecated_or_expired(model, sig.as_ref(), today);
        }
        return;
    }

    let id_set: HashSet<String> = models
        .iter()
        .map(|m| m.id.trim().to_ascii_lowercase())
        .collect();

    // Count unique labs among matched models to distinguish mono-provider vs aggregator.
    let mut matched_labs: HashSet<String> = HashSet::new();
    let mut candidates: Vec<Candidate> = Vec::new();

    for (index, model) in models.iter().enumerate() {
        let sig = catalog.signals_for(&model.id);
        let has_provider_api = model
            .field_sources
            .as_ref()
            .is_some_and(|s| s.has_provider_api());
        let matched_catalog = sig.as_ref().is_some_and(|s| s.matched_catalog);

        if has_provider_api || matched_catalog {
            if let Some(lab) = resolve_lab(&model.id, sig.as_ref()) {
                matched_labs.insert(lab);
            }
        }

        if !passes_hard_filter(model, sig.as_ref(), &id_set, today) {
            continue;
        }

        let lab = resolve_lab(&model.id, sig.as_ref()).unwrap_or_else(|| "other".to_string());
        let family = resolve_family(&model.id, sig.as_ref());
        let semver = extract_semver(&model.id);
        let is_dated = strip_date_suffix(&model.id).is_some();

        let release_date = sig
            .as_ref()
            .and_then(|s| s.release_date.as_deref())
            .and_then(normalize_date);
        let created = sig.as_ref().and_then(|s| s.created);
        let effective_date = release_date.or_else(|| created.map(utc_date_from_secs));

        candidates.push(Candidate {
            index,
            id: model.id.clone(),
            lab,
            family,
            is_alias_target: sig.as_ref().is_some_and(|s| s.is_alias_target),
            effective_date,
            created,
            coding_agent_index: sig.as_ref().and_then(|s| s.coding_agent_index),
            intelligence_index: sig.as_ref().and_then(|s| s.intelligence_index),
            is_open_weight: sig.as_ref().and_then(|s| s.is_open_weight),
            semver,
            is_dated,
        });
    }

    // Fallback for private/local servers with custom model names unknown to catalogs.
    if candidates.is_empty() {
        let fallback_cap = if models.len() <= 10 { models.len() } else { 8 };
        let mut enabled_count = 0;
        for model in models.iter_mut() {
            if !model.decision && !is_non_chat_by_id(&model.id) && enabled_count < fallback_cap {
                model.enabled = true;
                enabled_count += 1;
            } else {
                model.enabled = false;
            }
        }
        return;
    }

    // 2. Deduplicate by `(lab, family)` keeping the single most current model.
    let mut by_family: HashMap<(String, String), Candidate> = HashMap::new();
    for cand in candidates {
        let key = (cand.lab.clone(), cand.family.clone());
        match by_family.get(&key) {
            Some(existing) if compare_within_family(&cand, existing) != Ordering::Greater => {}
            _ => {
                by_family.insert(key, cand);
            }
        }
    }

    let winners: Vec<Candidate> = by_family.into_values().collect();
    let is_aggregator = matched_labs.len() >= 3;

    let selected_indices: HashSet<usize> = if !is_aggregator {
        winners.into_iter().map(|c| c.index).collect()
    } else {
        select_aggregator_quota(winners, today)
    };

    for (index, model) in models.iter_mut().enumerate() {
        model.enabled = selected_indices.contains(&index);
    }
}

#[derive(Debug, Clone)]
struct Candidate {
    index: usize,
    id: String,
    lab: String,
    family: String,
    is_alias_target: bool,
    /// Unified `YYYY-MM-DD` freshness date (`models.dev` release_date or OpenRouter created).
    effective_date: Option<String>,
    created: Option<u64>,
    coding_agent_index: Option<f64>,
    intelligence_index: Option<f64>,
    is_open_weight: Option<bool>,
    semver: (u32, u32, u32),
    is_dated: bool,
}

impl Candidate {
    /// Single 0–100 Artificial Analysis score (preferring coding_agent_index when present).
    /// Using one combined score prevents a weaker model with `coding_agent_index` from
    /// beating a stronger/newer model that only has `intelligence_index` populated.
    fn benchmark_score(&self) -> Option<f64> {
        self.coding_agent_index.or(self.intelligence_index)
    }

    fn has_benchmark(&self) -> bool {
        self.benchmark_score().is_some()
    }
}

fn select_aggregator_quota(winners: Vec<Candidate>, today: &str) -> HashSet<usize> {
    let mut selected: HashSet<usize> = HashSet::new();
    let mut by_lab: HashMap<String, Vec<Candidate>> = HashMap::new();
    for w in winners {
        by_lab.entry(w.lab.clone()).or_default().push(w);
    }

    // 1. Core labs (Anthropic, OpenAI, Google): up to 3 top families each, <= 9 total.
    let mut core_picked = 0usize;
    for core_lab in CORE_LABS {
        if let Some(mut lab_models) = by_lab.remove(*core_lab) {
            lab_models.sort_by(|a, b| compare_core_family_rank(b, a, today));
            let remaining_core = CORE_TOTAL_CAP.saturating_sub(core_picked);
            let take = CORE_PER_LAB_CAP.min(remaining_core);
            for cand in lab_models.into_iter().take(take) {
                selected.insert(cand.index);
                core_picked += 1;
            }
        }
    }

    // 2. Priority secondary labs first (max 1 best model per lab), then verified niche labs.
    let mut priority_best: Vec<Candidate> = Vec::new();
    let mut niche_best: Vec<Candidate> = Vec::new();
    for (lab, mut lab_models) in by_lab {
        lab_models.sort_by(|a, b| compare_other_lab_rank(b, a, today));
        if let Some(best) = lab_models.into_iter().next() {
            if is_priority_other_lab(&lab) {
                priority_best.push(best);
            } else if best.has_benchmark() && model_class_tier(&best.id, best.is_open_weight) > 0 {
                niche_best.push(best);
            }
        }
    }
    priority_best.sort_by(|a, b| compare_other_lab_rank(b, a, today));
    niche_best.sort_by(|a, b| compare_other_lab_rank(b, a, today));

    for cand in priority_best.into_iter().chain(niche_best) {
        if selected.len() >= AGGREGATOR_BUDGET {
            break;
        }
        selected.insert(cand.index);
    }

    selected
}

fn is_priority_other_lab(lab: &str) -> bool {
    PRIORITY_OTHER_LABS.contains(&lab)
}

/// Priority within a `(lab, family)` group (Greater = better):
/// 1. OpenRouter `aliasTarget` (`-latest` redirect)
/// 2. Unified freshness date (`release_date` or `created` as `YYYY-MM-DD`)
/// 3. Highest semver in model ID
/// 4. Exact `created` timestamp
/// 5. Clean non-dated ID > dated ID, shorter ID, lexicographical ID
fn compare_within_family(a: &Candidate, b: &Candidate) -> Ordering {
    a.is_alias_target
        .cmp(&b.is_alias_target)
        .then_with(|| a.effective_date.cmp(&b.effective_date))
        .then_with(|| a.semver.cmp(&b.semver))
        .then_with(|| a.created.cmp(&b.created))
        .then_with(|| (!a.is_dated).cmp(&(!b.is_dated)))
        .then_with(|| b.id.len().cmp(&a.id.len()))
        .then_with(|| b.id.cmp(&a.id))
}

/// Rank families inside a core lab (Greater = higher priority for the 3 slots).
/// Prefers current-generation freshness first, then unified Artificial Analysis score,
/// avoiding hardcoded legacy tier names (`mini`, `pro`).
fn compare_core_family_rank(a: &Candidate, b: &Candidate, today: &str) -> Ordering {
    let a_fresh = is_within_months(a.effective_date.as_deref(), today, CORE_FRESH_MONTHS_WINDOW);
    let b_fresh = is_within_months(b.effective_date.as_deref(), today, CORE_FRESH_MONTHS_WINDOW);
    a_fresh
        .cmp(&b_fresh)
        .then_with(|| compare_f64_opt(a.benchmark_score(), b.benchmark_score()))
        .then_with(|| a.effective_date.cmp(&b.effective_date))
        .then_with(|| a.semver.cmp(&b.semver))
        .then_with(|| model_class_tier(&a.id, a.is_open_weight).cmp(&model_class_tier(&b.id, b.is_open_weight)))
        .then_with(|| a.created.cmp(&b.created))
        .then_with(|| b.id.cmp(&a.id))
}

/// Classifies model size/tier without binding to specific vendor codenames:
/// 2 = flagship/commercial, 1 = mid/flash/open-weight, 0 = mini/lite/small.
fn model_class_tier(id: &str, is_open_weight: Option<bool>) -> u8 {
    let lower = id.to_ascii_lowercase();
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    let tokens: Vec<&str> = short.split(['-', '_', ' ', ':']).collect();
    let is_small_word = tokens.iter().any(|t| {
        matches!(*t, "mini" | "nano" | "lite" | "small" | "tiny" | "air")
    });
    let is_small_params = tokens.iter().any(|t| {
        t.strip_suffix('b')
            .and_then(|n| n.parse::<f64>().ok())
            .is_some_and(|n| n > 0.0 && n <= 40.0)
    });
    if is_small_word || is_small_params {
        return 0;
    }
    if is_open_weight == Some(true) {
        return 1;
    }
    if tokens.iter().any(|t| matches!(*t, "flash" | "medium" | "haiku" | "coder")) {
        return 1;
    }
    2
}

/// Rank non-core lab winners: prefer recent models (last 9 months), then
/// Artificial Analysis `coding_agent_index` and `intelligence_index`, then
/// commercial flagship over open-weight/mini, then freshness.
fn compare_other_lab_rank(a: &Candidate, b: &Candidate, today: &str) -> Ordering {
    let a_fresh = is_within_months(a.effective_date.as_deref(), today, FRESH_MONTHS_WINDOW);
    let b_fresh = is_within_months(b.effective_date.as_deref(), today, FRESH_MONTHS_WINDOW);
    a_fresh
        .cmp(&b_fresh)
        .then_with(|| compare_f64_opt(a.benchmark_score(), b.benchmark_score()))
        .then_with(|| (!a.is_open_weight.unwrap_or(false)).cmp(&(!b.is_open_weight.unwrap_or(false))))
        .then_with(|| model_class_tier(&a.id, a.is_open_weight).cmp(&model_class_tier(&b.id, b.is_open_weight)))
        .then_with(|| a.effective_date.cmp(&b.effective_date))
        .then_with(|| a.semver.cmp(&b.semver))
        .then_with(|| a.created.cmp(&b.created))
        .then_with(|| b.id.cmp(&a.id))
}

fn compare_f64_opt(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

pub(crate) fn passes_hard_filter(
    model: &ModelInfo,
    sig: Option<&CatalogSignals>,
    all_ids: &HashSet<String>,
    today: &str,
) -> bool {
    // 1. Decision models are never auto-enabled in chat.
    if model.decision || is_decision_candidate(model) {
        return false;
    }

    // 2. Non-chat or media-generation models (by output modalities, tools support, or ID patterns).
    if let Some(outputs) = sig.and_then(|s| s.output_modalities.as_deref()) {
        if !outputs.is_empty() {
            let has_text = outputs.iter().any(|m| m == "text");
            let has_media = outputs
                .iter()
                .any(|m| matches!(m.as_str(), "image" | "audio" | "video"));
            if !has_text || has_media {
                return false;
            }
        }
    }
    if let Some(params) = model.supported_parameters.as_deref() {
        if !params.is_empty()
            && !params
                .iter()
                .any(|p| matches!(p.as_str(), "tools" | "tool_choice" | "function_calling"))
        {
            return false;
        }
    }
    if is_non_chat_by_id(&model.id) || is_non_chat_by_id(&model.display_name) {
        return false;
    }

    // 3. Deprecated or expired models.
    if is_deprecated_or_expired(model, sig, today) {
        return false;
    }

    // 4. Wrappers, special variants, and redundant dated snapshots.
    let display_lower = model.display_name.to_ascii_lowercase();
    if is_wrapper_or_variant(&model.id)
        || display_lower.contains("(tee)")
        || display_lower.contains("(batch)")
    {
        return false;
    }
    if let Some(base) = strip_date_suffix(&model.id) {
        if all_ids.contains(&base.to_ascii_lowercase()) {
            return false;
        }
    }

    // 5. Must match either provider API metadata or a public catalog.
    let has_provider_api = model
        .field_sources
        .as_ref()
        .is_some_and(|s| s.has_provider_api());
    let matched_catalog = sig.is_some_and(|s| s.matched_catalog);
    if !has_provider_api && !matched_catalog {
        return false;
    }

    true
}

pub(crate) fn is_decision_candidate(model: &ModelInfo) -> bool {
    if model.decision {
        return true;
    }
    if model
        .supported_parameters
        .as_ref()
        .is_some_and(|params| params.iter().any(|p| p == "systemone" || p == "decision"))
    {
        return true;
    }
    let lower = model.id.to_ascii_lowercase();
    lower.contains("decision") || lower.contains("systemone")
}

pub(crate) fn is_non_chat_by_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    NON_CHAT_PATTERNS.iter().any(|pat| short.contains(pat))
}

pub(crate) fn is_wrapper_or_variant(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    if PROXY_PREFIXES
        .iter()
        .any(|p| lower.starts_with(p) || short.starts_with(p))
    {
        return true;
    }
    if VARIANT_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return true;
    }
    // TEE confidential-compute and async batch variants (e.g. `...-tee`, `...-batch`).
    if short.ends_with("-tee")
        || short.contains("-tee-")
        || short.ends_with("-batch")
        || short.contains("-batch-")
    {
        return true;
    }
    // OpenAI web/chat-only endpoints (`chatgpt-*`, `gpt-*-chat*`, `gpt-chat*`).
    if short.starts_with("chatgpt-")
        || short == "gpt-chat"
        || short.starts_with("gpt-chat-")
        || (short.starts_with("gpt-")
            && (short.ends_with("-chat")
                || short.ends_with("-chat-latest")
                || short.contains("-chat-")))
    {
        return true;
    }
    false
}

fn is_deprecated_or_expired(model: &ModelInfo, sig: Option<&CatalogSignals>, today: &str) -> bool {
    let lower = model.id.to_ascii_lowercase();
    if lower.contains(":deprecated") {
        return true;
    }
    if sig
        .and_then(|s| s.status.as_deref())
        .is_some_and(|s| s.eq_ignore_ascii_case("deprecated"))
    {
        return true;
    }
    let exp = model
        .expiration_date
        .as_deref()
        .or_else(|| sig.and_then(|s| s.expiration_date.as_deref()));
    if let Some(date) = exp.and_then(normalize_date) {
        if date.as_str() < today {
            return true;
        }
    }
    false
}

/// Strips a trailing `-YYYYMMDD`, `_YYYYMMDD`, `-YYYY-MM-DD`, or `-MMDD` snapshot suffix.
pub(crate) fn strip_date_suffix(id: &str) -> Option<String> {
    let trimmed = id.trim();
    if let Some((base, tail)) = trimmed.rsplit_once(['-', '_']) {
        if tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) && !base.is_empty() {
            let year: u32 = tail[0..4].parse().ok()?;
            if (2020..=2099).contains(&year) {
                return Some(base.to_string());
            }
        }
        if tail.len() == 4 && tail.bytes().all(|b| b.is_ascii_digit()) && !base.is_empty() {
            let month: u32 = tail[0..2].parse().ok()?;
            let day: u32 = tail[2..4].parse().ok()?;
            if (1..=12).contains(&month) && (1..=31).contains(&day) {
                return Some(base.to_string());
            }
        }
    }
    if trimmed.len() > 11 {
        let split_at = trimmed.len() - 11;
        let sep = trimmed.as_bytes()[split_at];
        let date = &trimmed[split_at + 1..];
        if (sep == b'-' || sep == b'_')
            && date.len() == 10
            && date.as_bytes()[4] == b'-'
            && date.as_bytes()[7] == b'-'
            && date[0..4].bytes().all(|b| b.is_ascii_digit())
            && date[5..7].bytes().all(|b| b.is_ascii_digit())
            && date[8..10].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(trimmed[..split_at].to_string());
        }
    }
    None
}

pub(crate) fn resolve_lab(id: &str, sig: Option<&CatalogSignals>) -> Option<String> {
    let lower = id.trim().to_ascii_lowercase();
    if let Some((prefix, _)) = lower.split_once('/') {
        if let Some(norm) = normalize_lab_name(prefix) {
            return Some(norm);
        }
    }
    if let Some(lab) = sig.and_then(|s| s.lab.as_deref()) {
        if let Some(norm) = normalize_lab_name(lab) {
            return Some(norm);
        }
    }
    if let Some(slug) = sig.and_then(|s| s.canonical_slug.as_deref()) {
        if let Some((prefix, _)) = slug.split_once('/') {
            if let Some(norm) = normalize_lab_name(prefix) {
                return Some(norm);
            }
        }
    }
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    infer_lab_from_model_name(short)
}

fn normalize_lab_name(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || matches!(s.as_str(), "models" | "openrouter" | "custom") {
        return None;
    }
    let mapped = match s.as_str() {
        "anthropic" => "anthropic",
        "openai" => "openai",
        "google" | "google-ai-studio" | "google-vertex" => "google",
        "deepseek" => "deepseek",
        "x-ai" | "xai" => "xai",
        "qwen" | "alibaba" => "qwen",
        "mistral" | "mistralai" => "mistral",
        "moonshot" | "moonshotai" => "moonshot",
        "meta" | "meta-llama" => "meta",
        "z-ai" | "zai" | "zhipu" | "zhipuai" => "zai",
        "cohere" => "cohere",
        "minimax" => "minimax",
        "xiaomi" => "xiaomi",
        other => other,
    };
    Some(mapped.to_string())
}

fn infer_lab_from_model_name(short: &str) -> Option<String> {
    let lab = if short.starts_with("claude") {
        "anthropic"
    } else if short.starts_with("gpt-")
        || short.starts_with("chatgpt-")
        || short == "o1"
        || short.starts_with("o1-")
        || short == "o3"
        || short.starts_with("o3-")
        || short == "o4"
        || short.starts_with("o4-")
    {
        "openai"
    } else if short.starts_with("gemini") || short.starts_with("gemma") {
        "google"
    } else if short.starts_with("deepseek") {
        "deepseek"
    } else if short.starts_with("grok") {
        "xai"
    } else if short.starts_with("qwen") || short.starts_with("qwq") {
        "qwen"
    } else if short.starts_with("mistral")
        || short.starts_with("codestral")
        || short.starts_with("devstral")
        || short.starts_with("pixtral")
        || short.starts_with("ministral")
    {
        "mistral"
    } else if short.starts_with("kimi") || short.starts_with("moonshot") {
        "moonshot"
    } else if short.starts_with("llama") {
        "meta"
    } else if short.starts_with("glm") {
        "zai"
    } else if short.starts_with("command") {
        "cohere"
    } else if short.starts_with("minimax") {
        "minimax"
    } else if short.starts_with("mimo") {
        "xiaomi"
    } else {
        return None;
    };
    Some(lab.to_string())
}

pub(crate) fn resolve_family(id: &str, sig: Option<&CatalogSignals>) -> String {
    let lower = id.trim().to_ascii_lowercase();
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    let base = strip_date_suffix(short).unwrap_or_else(|| short.to_string());
    let base = base
        .trim_end_matches("-latest")
        .trim_end_matches(":latest")
        .trim_end_matches("-preview");

    if base.starts_with("claude-") {
        if base.contains("opus") {
            return "claude-opus".to_string();
        }
        if base.contains("sonnet") {
            return "claude-sonnet".to_string();
        }
        if base.contains("haiku") {
            return "claude-haiku".to_string();
        }
    }
    if base.starts_with("deepseek-") {
        if base.contains("reasoner") || base.contains("-r1") {
            return "deepseek-reasoner".to_string();
        }
        return "deepseek".to_string();
    }

    // Derive tier-specific family from non-version ID tokens (e.g. `gemini-4-hydrogen` ->
    // `gemini-hydrogen`, `gpt-6.2-sol` -> `gpt-sol`, `claude-fable-5.2` -> `claude-fable`).
    // This prevents coarse catalog `family` labels like `gemini-4` or `gpt` from collapsing
    // distinct tiers into one slot.
    let tokens: Vec<&str> = base
        .split('-')
        .filter(|tok| !tok.is_empty() && !is_version_token(tok))
        .collect();
    if tokens.len() >= 2 {
        return tokens.join("-");
    }

    if let Some(family) = sig.and_then(|s| s.family.as_deref()) {
        let cleaned = family.trim().to_ascii_lowercase();
        if !cleaned.is_empty() {
            return cleaned;
        }
    }

    if tokens.is_empty() {
        base.to_string()
    } else {
        tokens.join("-")
    }
}

fn is_version_token(tok: &str) -> bool {
    let s = tok.strip_prefix('v').unwrap_or(tok);
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && s.bytes().any(|b| b.is_ascii_digit())
}

/// Extracts `(major, minor, patch)` from a model ID (ignoring 8-digit dates).
pub(crate) fn extract_semver(id: &str) -> (u32, u32, u32) {
    let lower = id.trim().to_ascii_lowercase();
    let short = lower.rsplit_once('/').map_or(lower.as_str(), |(_, s)| s);
    let clean = strip_date_suffix(short).unwrap_or_else(|| short.to_string());
    let mut nums: Vec<u32> = Vec::new();
    for seg in clean.split(['-', '_', ' ']) {
        let s = seg.strip_prefix('v').unwrap_or(seg);
        if s.is_empty() {
            continue;
        }
        if s.contains('.') && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            for part in s.split('.') {
                if let Ok(n) = part.parse::<u32>() {
                    if n < 2000 {
                        nums.push(n);
                    }
                }
            }
            continue;
        }
        if s.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = s.parse::<u32>() {
                if n < 2000 {
                    nums.push(n);
                }
            }
            continue;
        }
        // Handle compact forms like `o3`, `o4`, `r1`, `qwen3`.
        let digits: String = s
            .chars()
            .skip_while(|c| c.is_ascii_alphabetic())
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if !digits.is_empty() {
            for part in digits.split('.') {
                if let Ok(n) = part.parse::<u32>() {
                    if n < 2000 {
                        nums.push(n);
                    }
                }
            }
        }
    }
    (
        nums.first().copied().unwrap_or(0),
        nums.get(1).copied().unwrap_or(0),
        nums.get(2).copied().unwrap_or(0),
    )
}

fn normalize_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let prefix = &s[..10];
        if prefix[0..4].bytes().all(|b| b.is_ascii_digit())
            && prefix[5..7].bytes().all(|b| b.is_ascii_digit())
            && prefix[8..10].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(prefix.to_string());
        }
    }
    if s.len() == 7 && s.as_bytes()[4] == b'-' {
        if s[0..4].bytes().all(|b| b.is_ascii_digit())
            && s[5..7].bytes().all(|b| b.is_ascii_digit())
        {
            return Some(format!("{s}-01"));
        }
    }
    None
}

fn is_within_months(release_date: Option<&str>, today: &str, months: i32) -> bool {
    let Some(rel) = release_date else {
        return false;
    };
    let Some((ry, rm)) = parse_ym(rel) else {
        return false;
    };
    let Some((ty, tm)) = parse_ym(today) else {
        return false;
    };
    let diff = (ty - ry) * 12 + (tm - rm);
    diff <= months
}

fn parse_ym(date: &str) -> Option<(i32, i32)> {
    let y: i32 = date.get(0..4)?.parse().ok()?;
    let m: i32 = date.get(5..7)?.parse().ok()?;
    Some((y, m))
}

fn current_utc_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    utc_date_from_secs(secs)
}

fn utc_date_from_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    // Howard Hinnant's civil_from_days algorithm (Gregorian UTC date).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::models::catalog::absorb_openrouter;
    use crate::usage::{unknown_model, CatalogSource, FieldSource, ModelFieldSources};

    fn matched_model(id: &str) -> ModelInfo {
        let mut m = unknown_model(id);
        m.field_sources = Some(ModelFieldSources {
            context: Some(FieldSource::ProviderApi),
            ..Default::default()
        });
        m
    }

    #[test]
    fn hard_filter_blocks_noise_and_stamps_decision_models() {
        let mut models = vec![
            matched_model("anthropic/claude-sonnet-4-6"),
            matched_model("anthropic/claude-sonnet-4-6-20260214"), // dated dup
            matched_model("cursor-claude-sonnet-4-6"),              // proxy wrapper
            matched_model("windsurf-gpt-5"),                        // proxy wrapper
            matched_model("cline-deepseek-v3"),                     // proxy wrapper
            matched_model("anthropic/claude-sonnet-4-6:thinking"),  // variant suffix
            matched_model("anthropic/claude-sonnet-4-6[1m]"),       // variant suffix
            matched_model("deepseek/deepseek-chat:free"),           // variant suffix
            matched_model("openai/text-embedding-3-large"),         // non-chat
            matched_model("openai/whisper-1"),                      // non-chat
            matched_model("openai/dall-e-3"),                       // non-chat
            matched_model("cohere/rerank-v3.5"),                    // non-chat
            matched_model("openai/omni-moderation-latest"),         // non-chat
            matched_model("custom/my-decision-scorer"),             // decision
            matched_model("openai/gpt-4-legacy"),                   // expired
            unknown_model("mystery-unmatched-model"),               // unmatched
        ];
        models[14].expiration_date = Some("2025-01-01".to_string());

        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::json!({
                "data": [
                    { "id": "anthropic/claude-sonnet-4-6", "created": 1770000000, "architecture": { "output_modalities": ["text"] } }
                ]
            }),
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        apply_smart_selection_at(&mut models, &catalog, Protocol::OpenAi, "2026-12-18");

        // Only the clean chat model is enabled.
        let enabled_ids: Vec<&str> = models
            .iter()
            .filter(|m| m.enabled)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(enabled_ids, vec!["anthropic/claude-sonnet-4-6"]);

        // Decision model was automatically stamped as decision = true.
        let dec = models
            .iter()
            .find(|m| m.id == "custom/my-decision-scorer")
            .unwrap();
        assert!(dec.decision);
        assert!(!dec.enabled);

        // Filtered models stay in the list for manual enabling.
        assert_eq!(models.len(), 16);
    }

    #[test]
    fn family_dedup_follows_alias_target_then_release_date_then_created_then_semver() {
        let mut catalog = Catalog::default();
        absorb_openrouter(
            &mut catalog,
            &serde_json::json!({
                "data": [
                    {
                        "id": "anthropic/claude-sonnet-latest",
                        "aliasTarget": "anthropic/claude-sonnet-4-6"
                    },
                    {
                        "id": "anthropic/claude-sonnet-4-5",
                        "created": 1760000000
                    },
                    {
                        "id": "anthropic/claude-sonnet-4-6",
                        "created": 1750000000
                    },
                    {
                        "id": "anthropic/claude-opus-4-6",
                        "created": 1750000000
                    },
                    {
                        "id": "anthropic/claude-opus-4-8",
                        "created": 1750000000
                    }
                ]
            }),
            FieldSource::CatalogExact {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut models = vec![
            matched_model("anthropic/claude-sonnet-4-5"),
            matched_model("anthropic/claude-sonnet-4-6"),
            matched_model("anthropic/claude-opus-4-6"),
            matched_model("anthropic/claude-opus-4-8"),
        ];

        apply_smart_selection_at(&mut models, &catalog, Protocol::Anthropic, "2026-12-18");

        let mut enabled: Vec<&str> = models
            .iter()
            .filter(|m| m.enabled)
            .map(|m| m.id.as_str())
            .collect();
        enabled.sort();
        assert_eq!(
            enabled,
            vec!["anthropic/claude-opus-4-8", "anthropic/claude-sonnet-4-6"]
        );
    }

    #[test]
    fn aggregator_applies_core_and_other_lab_quotas_within_budget() {
        let mut catalog = Catalog::default();
        let data = serde_json::json!({
            "data": [
                // Core: Anthropic (4 families -> cap 3)
                { "id": "anthropic/claude-opus-4-8", "created": 1790000000, "benchmarks": { "intelligence_index": 82.0 } },
                { "id": "anthropic/claude-sonnet-4-6", "created": 1789000000, "benchmarks": { "intelligence_index": 76.0 } },
                { "id": "anthropic/claude-haiku-4-5", "created": 1788000000, "benchmarks": { "intelligence_index": 64.0 } },
                { "id": "anthropic/claude-instant-2", "created": 1700000000, "benchmarks": { "intelligence_index": 40.0 } },
                // Core: OpenAI (3 families)
                { "id": "openai/gpt-5", "created": 1790000000, "benchmarks": { "intelligence_index": 81.0 } },
                { "id": "openai/gpt-5-mini", "created": 1789000000, "benchmarks": { "intelligence_index": 70.0 } },
                { "id": "openai/gpt-5-nano", "created": 1788000000, "benchmarks": { "intelligence_index": 58.0 } },
                // Core: Google (2 families -> total core = 8)
                { "id": "google/gemini-2.5-pro", "created": 1790000000, "benchmarks": { "intelligence_index": 79.0 } },
                { "id": "google/gemini-2.5-flash", "created": 1789000000, "benchmarks": { "intelligence_index": 71.0 } },
                // Other labs (each has 2 families -> max 1 per lab)
                { "id": "deepseek/deepseek-v3", "created": 1785000000, "benchmarks": { "intelligence_index": 72.0 } },
                { "id": "deepseek/deepseek-r1", "created": 1786000000, "benchmarks": { "intelligence_index": 77.0 } },
                { "id": "x-ai/grok-4", "created": 1786000000, "benchmarks": { "intelligence_index": 75.0 } },
                { "id": "x-ai/grok-4-mini", "created": 1780000000, "benchmarks": { "intelligence_index": 60.0 } },
                { "id": "qwen/qwen3-235b", "created": 1785000000, "benchmarks": { "intelligence_index": 73.0 } },
                { "id": "mistralai/mistral-large-3", "created": 1784000000, "benchmarks": { "intelligence_index": 68.0 } },
                { "id": "moonshotai/kimi-k2", "created": 1785000000, "benchmarks": { "intelligence_index": 74.0 } },
                { "id": "z-ai/glm-5", "created": 1783000000, "benchmarks": { "intelligence_index": 69.0 } },
                { "id": "meta-llama/llama-4-maverick", "created": 1782000000, "benchmarks": { "intelligence_index": 67.0 } },
                { "id": "cohere/command-a", "created": 1770000000, "benchmarks": { "intelligence_index": 55.0 } }
            ]
        });
        absorb_openrouter(
            &mut catalog,
            &data,
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut models: Vec<ModelInfo> = data["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| matched_model(v["id"].as_str().unwrap()))
            .collect();

        apply_smart_selection_at(&mut models, &catalog, Protocol::OpenAi, "2026-12-18");

        let enabled: Vec<&ModelInfo> = models.iter().filter(|m| m.enabled).collect();
        assert_eq!(enabled.len(), AGGREGATOR_BUDGET);

        // At most 1 DeepSeek and 1 xAI model (the higher intelligence_index wins).
        let deepseek: Vec<&str> = enabled
            .iter()
            .filter(|m| m.id.starts_with("deepseek/"))
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(deepseek, vec!["deepseek/deepseek-r1"]);

        let xai: Vec<&str> = enabled
            .iter()
            .filter(|m| m.id.starts_with("x-ai/"))
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(xai, vec!["x-ai/grok-4"]);

        // Lowest-ranked non-core lab (cohere) is dropped when budget of 15 is full.
        assert!(!enabled.iter().any(|m| m.id == "cohere/command-a"));
    }

    #[test]
    fn nested_artificial_analysis_benchmarks_and_unified_freshness_fix_real_world_selection() {
        let mut catalog = Catalog::default();
        // OpenRouter returns nested `benchmarks.artificial_analysis` and dot-separated versions.
        let or_data = serde_json::json!({
            "data": [
                {
                    "id": "anthropic/claude-opus-4.8",
                    "created": 1772000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 50.0, "coding_agent_index": 52.0 } }
                },
                {
                    "id": "anthropic/claude-opus-5.5",
                    "created": 1792000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 58.0, "coding_agent_index": 64.0 } }
                },
                {
                    "id": "openai/gpt-5.4-mini",
                    "created": 1775000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 41.0 } }
                },
                {
                    "id": "openai/gpt-chat-latest",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["text"] }
                },
                {
                    "id": "openai/gpt-6-astra",
                    "created": 1791000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 53.0, "coding_agent_index": 61.0 } }
                },
                {
                    "id": "openai/gpt-6.1-sol",
                    "created": 1793000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 52.0, "coding_agent_index": 59.0 } }
                },
                {
                    "id": "google/nano-banana-3",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["image", "text"] }
                },
                {
                    "id": "google/lyria-3-pro-preview",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["audio", "text"] }
                },
                {
                    "id": "google/gemini-3.1-pro-preview",
                    "created": 1770000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 44.0 } }
                },
                {
                    "id": "google/gemini-4-argon",
                    "created": 1792000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 53.0, "coding_agent_index": 58.0 } }
                },
                {
                    "id": "google/gemini-4-argon:batch",
                    "created": 1796000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 53.0, "coding_agent_index": 58.0 } }
                },
                {
                    "id": "deepseek/deepseek-v4.1-flash",
                    "created": 1790000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 47.0 } }
                },
                {
                    "id": "deepseek/deepseek-v4.1-flash-1214-tee",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["text"] }
                },
                {
                    "id": "qwen/qwen-max-3",
                    "created": 1788000000,
                    "is_open_weight": false,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 49.0 } }
                },
                {
                    "id": "qwen/qwen4-35b-a3b",
                    "created": 1795000000,
                    "is_open_weight": true,
                    "architecture": { "output_modalities": ["text"] }
                },
                {
                    "id": "amazon/ergo-1.0",
                    "created": 1791000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 45.0 } }
                },
                {
                    "id": "magicpath/juice-1",
                    "created": 1796000000,
                    "architecture": { "output_modalities": ["text"] }
                },
                {
                    "id": "upstage/solar-mini-4.5",
                    "created": 1796000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 30.0 } }
                }
            ]
        });
        absorb_openrouter(
            &mut catalog,
            &or_data,
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        // Simulate proxy IDs (hyphenated `claude-opus-4-8` vs dotted `claude-opus-5.5` + `free-` wrapper).
        let mut models = vec![
            matched_model("claude-opus-4-8"),
            matched_model("claude-opus-5.5"),
            matched_model("free-claude-opus-5.5"),
            matched_model("openai/gpt-5.4-mini"),
            matched_model("openai/gpt-chat-latest"),
            matched_model("openai/gpt-6-astra"),
            matched_model("openai/gpt-6.1-sol"),
            matched_model("google/nano-banana-3"),
            matched_model("google/lyria-3-pro-preview"),
            matched_model("google/gemini-3.1-pro-preview"),
            matched_model("google/gemini-4-argon"),
            matched_model("google/gemini-4-argon:batch"),
            matched_model("deepseek/deepseek-v4.1-flash"),
            matched_model("deepseek/deepseek-v4.1-flash-1214-tee"),
            matched_model("qwen/qwen-max-3"),
            matched_model("qwen/qwen4-35b-a3b"),
            matched_model("amazon/ergo-1.0"),
            matched_model("magicpath/juice-1"),
            matched_model("upstage/solar-mini-4.5"),
        ];

        apply_smart_selection_at(&mut models, &catalog, Protocol::OpenAi, "2026-12-18");

        let enabled: HashSet<&str> = models
            .iter()
            .filter(|m| m.enabled)
            .map(|m| m.id.as_str())
            .collect();

        // Opus 5.5 beats Opus 4-8; free- wrapper is excluded.
        assert!(enabled.contains("claude-opus-5.5"));
        assert!(!enabled.contains("claude-opus-4-8"));
        assert!(!enabled.contains("free-claude-opus-5.5"));

        // GPT-6 models selected; gpt-chat-latest excluded.
        assert!(enabled.contains("openai/gpt-6-astra"));
        assert!(enabled.contains("openai/gpt-6.1-sol"));
        assert!(!enabled.contains("openai/gpt-chat-latest"));

        // Media-output and batch variants excluded; Gemini 4 selected.
        assert!(!enabled.contains("google/nano-banana-3"));
        assert!(!enabled.contains("google/lyria-3-pro-preview"));
        assert!(enabled.contains("google/gemini-4-argon"));
        assert!(!enabled.contains("google/gemini-4-argon:batch"));

        // Regular DeepSeek selected; TEE variant excluded.
        assert!(enabled.contains("deepseek/deepseek-v4.1-flash"));
        assert!(!enabled.contains("deepseek/deepseek-v4.1-flash-1214-tee"));

        // Qwen flagship beats open-weight 35B A3B; Amazon Ergo included; unbenchmarked MagicPath & Solar Mini excluded.
        assert!(enabled.contains("qwen/qwen-max-3"));
        assert!(!enabled.contains("qwen/qwen4-35b-a3b"));
        assert!(enabled.contains("amazon/ergo-1.0"));
        assert!(!enabled.contains("magicpath/juice-1"));
        assert!(!enabled.contains("upstage/solar-mini-4.5"));
    }

    #[test]
    fn coarse_catalog_family_does_not_collapse_distinct_tiers_or_penalize_intelligence_only_score() {
        let mut catalog = Catalog::default();
        // Simulate models.dev grouping all Gemini 4 tiers under one coarse `gemini-4` family.
        let md_data = serde_json::json!({
            "google": {
                "models": {
                    "gemini-4-carbon": { "family": "gemini-4", "release_date": "2026-11-20" },
                    "gemini-4-neon": { "family": "gemini-4", "release_date": "2026-11-20" },
                    "gemini-4-hydrogen": { "family": "gemini-4", "release_date": "2026-11-20" },
                    "gemini-3.8-flash": { "family": "gemini-flash", "release_date": "2026-08-01" },
                    "gemini-3.5-flash-lite": { "family": "gemini-flash-lite", "release_date": "2026-07-15" }
                }
            }
        });
        crate::provider::models::catalog::absorb_models_dev_global(
            &mut catalog,
            &md_data,
            FieldSource::CatalogInferred {
                catalog: CatalogSource::ModelsDev,
            },
        );
        // Simulate OpenRouter where Hydrogen has only `intelligence_index` (no `coding_agent_index` yet),
        // while older Flash models have lower `coding_agent_index`.
        let or_data = serde_json::json!({
            "data": [
                {
                    "id": "google/gemini-4-carbon",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 62.0, "coding_agent_index": 66.0 } }
                },
                {
                    "id": "google/gemini-4-neon",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 58.0, "coding_agent_index": 61.0 } }
                },
                {
                    "id": "google/gemini-4-hydrogen",
                    "created": 1795000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 52.0 } }
                },
                {
                    "id": "google/gemini-3.8-flash",
                    "created": 1785000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 42.0, "coding_agent_index": 38.0 } }
                },
                {
                    "id": "google/gemini-3.5-flash-lite",
                    "created": 1784000000,
                    "architecture": { "output_modalities": ["text"] },
                    "benchmarks": { "artificial_analysis": { "intelligence_index": 31.0, "coding_agent_index": 26.0 } }
                },
                { "id": "anthropic/claude-opus-5.5", "created": 1795000000, "architecture": { "output_modalities": ["text"] } },
                { "id": "openai/gpt-6.3-sol-pro", "created": 1795000000, "architecture": { "output_modalities": ["text"] } }
            ]
        });
        absorb_openrouter(
            &mut catalog,
            &or_data,
            FieldSource::CatalogInferred {
                catalog: CatalogSource::OpenRouter,
            },
        );

        let mut models = vec![
            matched_model("google/gemini-4-carbon"),
            matched_model("google/gemini-4-neon"),
            matched_model("google/gemini-4-hydrogen"),
            matched_model("google/gemini-3.8-flash"),
            matched_model("google/gemini-3.5-flash-lite"),
            matched_model("anthropic/claude-opus-5.5"),
            matched_model("openai/gpt-6.3-sol-pro"),
        ];

        apply_smart_selection_at(&mut models, &catalog, Protocol::OpenAi, "2026-12-18");

        let google_enabled: HashSet<&str> = models
            .iter()
            .filter(|m| m.enabled && m.id.starts_with("google/"))
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            google_enabled,
            HashSet::from([
                "google/gemini-4-carbon",
                "google/gemini-4-neon",
                "google/gemini-4-hydrogen",
            ])
        );
    }
}
