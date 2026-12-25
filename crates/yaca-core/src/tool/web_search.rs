//! Keyless local web search (`WebSearch`) using a tiered multi-engine sweep.
//!
//! Architecture:
//! - **Tier 1 (parallel default):** DuckDuckGo (`html.duckduckgo.com` with
//!   `lite.duckduckgo.com` fallback) and Startpage (`GET /sp/search?query=...`),
//!   giving web & Google-indexed coverage with no mandatory paid API keys.
//! - **Tier 2 (automatic fallback / configurable):** Wikipedia MediaWiki API,
//!   Brave Search HTML, optional Yandex (opt-in via config), and optional Tavily
//!   (used automatically only if a key is already configured in keychain/env).
//! - **Resilience:** shared global time budget, primary/fallback browser HTTP
//!   transports on HTTP `202`/`403`, single transient retry within budget, early
//!   cancellation of slower in-flight engines once sufficient unique hits arrive,
//!   manual redirects with per-hop SSRF checks, and proxy env support.
//! - **Fusion & deduplication:** URL canonicalization (tracking-parameter strip,
//!   lowercase host, default port/fragment/trailing-slash cleanup), Reciprocal
//!   Rank Fusion (`k = 60`) with engine weights and `max_per_host`, plus
//!   per-turn query deduplication via [`TurnSearchCache`].

pub(crate) mod engines;
pub(crate) mod http;
pub(crate) mod rank;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::{PermissionKind, PermissionNeed};
use crate::settings::WebSearchSettings;
use crate::workspace::Workspace;

use self::engines::{
    canonical_engine_name, default_engines, EngineError, EngineOutput, SearchEngine, SearchQuery,
    TimeRange, KNOWN_ENGINES,
};
use self::http::SearchHttp;
use self::rank::{count_usable_unique, fuse_and_rank, normalize_query, RankedHit};
use super::net;
use super::{Narration, Tool, ToolCtx, ToolOutput};

const DEFAULT_RESULTS: usize = 5;
const MAX_RESULTS: usize = 20;
const MAX_TITLE_CHARS: usize = 200;
const MAX_SNIPPET_CHARS: usize = 420;
/// Grace window given to sibling Tier 1 engines for RRF fusion once one fast
/// engine already produced enough unique results, before cancelling slow peers.
const DEFAULT_EARLY_CANCEL_GRACE: Duration = Duration::from_millis(1_200);

// ---------------------------------------------------------------------------
// Per-turn query deduplication cache
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SearchCacheKey {
    query: String,
    time_range: Option<TimeRange>,
    engines: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedSearch {
    pub body: String,
    pub count: usize,
    pub engines_used: Vec<String>,
    pub truncated: bool,
}

enum CacheSlot {
    InFlight(Arc<Notify>),
    Ready(CachedSearch),
}

/// Per-turn cache preventing repeated identical `WebSearch` queries within a
/// single user turn from re-hitting external search engines or looping.
#[derive(Default)]
pub struct TurnSearchCache {
    entries: Mutex<HashMap<SearchCacheKey, CacheSlot>>,
}

enum CacheAcquire {
    Hit(CachedSearch),
    Leader(InFlightGuard),
}

struct InFlightGuard {
    cache: Arc<TurnSearchCache>,
    key: SearchCacheKey,
    notify: Arc<Notify>,
    committed: bool,
}

impl InFlightGuard {
    fn commit(mut self, value: CachedSearch) {
        let mut map = self.cache.entries.lock().unwrap();
        map.insert(self.key.clone(), CacheSlot::Ready(value));
        drop(map);
        self.committed = true;
        self.notify.notify_waiters();
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.committed {
            let mut map = self.cache.entries.lock().unwrap();
            if matches!(map.get(&self.key), Some(CacheSlot::InFlight(_))) {
                map.remove(&self.key);
            }
            drop(map);
            self.notify.notify_waiters();
        }
    }
}

impl TurnSearchCache {
    async fn acquire(
        self: &Arc<Self>,
        key: SearchCacheKey,
        cancel: &CancellationToken,
    ) -> Result<CacheAcquire, ToolError> {
        loop {
            let waiter = {
                let mut map = self.entries.lock().unwrap();
                match map.get(&key) {
                    Some(CacheSlot::Ready(cached)) => return Ok(CacheAcquire::Hit(cached.clone())),
                    Some(CacheSlot::InFlight(notify)) => notify.clone(),
                    None => {
                        let notify = Arc::new(Notify::new());
                        map.insert(key.clone(), CacheSlot::InFlight(notify.clone()));
                        return Ok(CacheAcquire::Leader(InFlightGuard {
                            cache: Arc::clone(self),
                            key,
                            notify,
                            committed: false,
                        }));
                    }
                }
            };
            tokio::select! {
                _ = cancel.cancelled() => return Err(ToolError::Cancelled),
                _ = waiter.notified() => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// WebSearch tool
// ---------------------------------------------------------------------------

type EngineList = Vec<Arc<dyn SearchEngine>>;

pub struct WebSearch {
    settings: WebSearchSettings,
    engines: EngineList,
    http: SearchHttp,
    early_cancel_grace: Duration,
}

impl Default for WebSearch {
    fn default() -> Self {
        Self::with_settings(WebSearchSettings::default())
    }
}

impl WebSearch {
    pub fn with_settings(settings: WebSearchSettings) -> Self {
        WebSearch {
            settings,
            engines: default_engines(),
            http: SearchHttp::default(),
            early_cancel_grace: DEFAULT_EARLY_CANCEL_GRACE,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_custom(
        settings: WebSearchSettings,
        engines: EngineList,
        http: SearchHttp,
        early_cancel_grace: Duration,
    ) -> Self {
        WebSearch {
            settings,
            engines,
            http,
            early_cancel_grace,
        }
    }

    /// Resolves which engines run in Tier 1 and Tier 2 for this call.
    fn plan_tiers(
        &self,
        override_engines: Option<&[String]>,
    ) -> Result<(EngineList, EngineList), ToolError> {
        let configured: BTreeSet<&'static str> = self
            .settings
            .engines
            .iter()
            .filter_map(|raw| canonical_engine_name(raw))
            .collect();

        let requested = override_engines.filter(|list| !list.is_empty());
        let explicit = requested
            .or_else(|| (!self.settings.engines.is_empty()).then_some(self.settings.engines.as_slice()));

        if let Some(names) = explicit {
            let is_override = requested.is_some();
            let mut chosen = Vec::new();
            let mut seen = BTreeSet::new();
            for raw in names {
                let Some(canonical) = canonical_engine_name(raw) else {
                    return Err(ToolError::failed(format!(
                        "Unknown search engine \"{raw}\". Supported engines: {}.",
                        KNOWN_ENGINES.join(", ")
                    )));
                };
                if is_override && !configured.is_empty() && !configured.contains(canonical) {
                    return Err(ToolError::Rejected(format!(
                        "Search engine \"{canonical}\" is not in the configured allowed engines."
                    )));
                }
                if seen.insert(canonical) {
                    if let Some(engine) = self.engines.iter().find(|e| e.id() == canonical) {
                        if is_override
                            && configured.is_empty()
                            && engine.tier() == 2
                            && !engine.auto_fallback()
                            && canonical == "yandex"
                        {
                            return Err(ToolError::Rejected(
                                "Search engine \"yandex\" requires explicit configuration in webSearch.engines."
                                    .into(),
                            ));
                        }
                        chosen.push(Arc::clone(engine));
                    }
                }
            }
            if chosen.is_empty() {
                return Err(ToolError::failed("No valid search engines selected."));
            }
            return Ok((chosen, Vec::new()));
        }

        let tier1: Vec<Arc<dyn SearchEngine>> = self
            .engines
            .iter()
            .filter(|e| e.tier() == 1)
            .cloned()
            .collect();
        let tier2: Vec<Arc<dyn SearchEngine>> = self
            .engines
            .iter()
            .filter(|e| e.tier() == 2 && e.auto_fallback())
            .cloned()
            .collect();
        Ok((tier1, tier2))
    }

    async fn run_tier(
        &self,
        engines: &[Arc<dyn SearchEngine>],
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<TierOutcome, ToolError> {
        if engines.is_empty() {
            return Ok(TierOutcome::default());
        }
        let tier_cancel = cancel.child_token();
        let mut join_set: JoinSet<(String, f64, Result<Vec<engines::RawHit>, EngineError>)> =
            JoinSet::new();

        for engine in engines {
            let engine = Arc::clone(engine);
            let http = self.http.clone();
            let query = query.clone();
            let child_cancel = tier_cancel.clone();
            join_set.spawn(async move {
                let id = engine.id().to_string();
                let weight = engine.weight();
                let res = engine.search(&http, &query, deadline, &child_cancel).await;
                (id, weight, res)
            });
        }

        let mut outcome = TierOutcome::default();
        let mut grace_deadline: Option<Instant> = None;

        while !join_set.is_empty() {
            let next_item = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    tier_cancel.cancel();
                    join_set.abort_all();
                    return Err(ToolError::Cancelled);
                }
                _ = tokio::time::sleep_until(deadline) => {
                    outcome.timed_out = true;
                    tier_cancel.cancel();
                    join_set.abort_all();
                    break;
                }
                _ = async {
                    if let Some(at) = grace_deadline {
                        tokio::time::sleep_until(at).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    // Enough unique hits have arrived from fast engines; cancel slow peers.
                    tier_cancel.cancel();
                    join_set.abort_all();
                    break;
                }
                res = join_set.join_next() => res,
            };

            let Some(joined) = next_item else { break };
            match joined {
                Ok((id, weight, Ok(hits))) => {
                    if hits.is_empty() {
                        outcome.had_empty_success = true;
                    } else {
                        outcome.outputs.push(EngineOutput {
                            engine: id,
                            weight,
                            hits,
                        });
                    }
                    let usable =
                        count_usable_unique(&outcome.outputs, self.settings.max_per_host);
                    if usable >= query.max_results {
                        if outcome.outputs.len() >= 2 {
                            tier_cancel.cancel();
                            join_set.abort_all();
                            break;
                        }
                        if grace_deadline.is_none() {
                            let target = Instant::now() + self.early_cancel_grace;
                            grace_deadline = Some(target.min(deadline));
                        }
                    }
                }
                Ok((id, _, Err(EngineError::Cancelled))) => {
                    if cancel.is_cancelled() {
                        tier_cancel.cancel();
                        join_set.abort_all();
                        return Err(ToolError::Cancelled);
                    }
                    outcome.errors.push((id, EngineError::Cancelled));
                }
                Ok((id, _, Err(err))) => {
                    if matches!(err, EngineError::Timeout) {
                        outcome.timed_out = true;
                    }
                    outcome.errors.push((id, err));
                }
                Err(join_err) => {
                    if !join_err.is_cancelled() {
                        outcome.errors.push((
                            "engine".into(),
                            EngineError::Network(format!("task failed: {join_err}")),
                        ));
                    }
                }
            }
        }

        Ok(outcome)
    }
}

#[derive(Default)]
struct TierOutcome {
    outputs: Vec<EngineOutput>,
    errors: Vec<(String, EngineError)>,
    had_empty_success: bool,
    timed_out: bool,
}

fn asked(input: &Value) -> Option<&str> {
    input["query"]
        .as_str()
        .map(str::trim)
        .filter(|q| !q.is_empty())
}

fn parse_query(input: &Value) -> Result<String, ToolError> {
    asked(input)
        .ok_or_else(|| ToolError::failed("No query provided."))
        .map(str::to_owned)
}

fn parse_max_results(input: &Value) -> usize {
    input["max_results"]
        .as_u64()
        .map(|n| usize::try_from(n).unwrap_or(MAX_RESULTS))
        .unwrap_or(DEFAULT_RESULTS)
        .clamp(1, MAX_RESULTS)
}

fn parse_time_range(input: &Value) -> Result<Option<TimeRange>, ToolError> {
    let Some(raw) = input["time_range"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    TimeRange::parse(raw)
        .map(Some)
        .ok_or_else(|| {
            ToolError::failed(format!(
                "Invalid time_range \"{raw}\". Allowed values: day, week, month, year."
            ))
        })
}

fn parse_engines(input: &Value) -> Option<Vec<String>> {
    let arr = input["engines"].as_array()?;
    let list: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    (!list.is_empty()).then_some(list)
}

fn cache_key(
    query: &str,
    time_range: Option<TimeRange>,
    override_engines: Option<&[String]>,
) -> SearchCacheKey {
    let engines = override_engines.map(|list| {
        let mut norm: Vec<String> = list
            .iter()
            .map(|e| {
                canonical_engine_name(e)
                    .map(str::to_string)
                    .unwrap_or_else(|| e.trim().to_ascii_lowercase())
            })
            .collect();
        norm.sort();
        norm.dedup();
        norm
    });
    SearchCacheKey {
        query: normalize_query(query),
        time_range,
        engines,
    }
}

/// Formats ranked hits into the compact, stable text layout sent to the model.
pub(crate) fn format_results(hits: &[RankedHit], max_output_chars: usize) -> (String, bool) {
    if hits.is_empty() {
        return ("No results found.".to_string(), false);
    }

    let mut out = String::new();
    for (idx, hit) in hits.iter().enumerate() {
        if idx > 0 {
            out.push_str("---\n");
        }
        let title = clip_chars(&hit.title, MAX_TITLE_CHARS);
        let snippet = clip_chars(&hit.snippet, MAX_SNIPPET_CHARS);
        out.push_str(&format!("{}. {title}\nURL: {}\n", idx + 1, hit.url));
        if !snippet.is_empty() {
            out.push_str(&format!("Snippet: {snippet}\n"));
        }
    }
    out.push_str("\nUse `WebFetch` to read the full content of the most relevant pages.");

    truncate_output(out, max_output_chars)
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut head: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    head.push('…');
    head
}

fn truncate_output(text: String, max_chars: usize) -> (String, bool) {
    let total = text.chars().count();
    if total <= max_chars {
        return (text, false);
    }
    let suffix = format!("\n\n(truncated, {total} chars total)");
    let keep = max_chars.saturating_sub(suffix.chars().count()).max(100);
    let head: String = text.chars().take(keep).collect();
    let head = head.trim_end();
    (format!("{head}{suffix}"), true)
}

#[async_trait]
impl Tool for WebSearch {
    fn name(&self) -> &'static str {
        "WebSearch"
    }

    fn description(&self) -> &'static str {
        "Search the web locally without API keys (DuckDuckGo and Startpage, with automatic \
         fallback). Returns titles, canonical URLs, and short snippets only — call WebFetch \
         on the most relevant URLs to read full page content."
    }

    fn properties(&self) -> Value {
        json!({
            "query": {
                "type": "string",
                "description": "Search query (keywords or a concise question, not a URL).",
            },
            "max_results": {
                "type": "integer",
                "description": "Maximum number of results to return (1 to 20, default 5).",
                "minimum": 1,
                "maximum": MAX_RESULTS,
            },
            "time_range": {
                "type": "string",
                "description": "Optional recency filter when supported by the search engine.",
                "enum": ["day", "week", "month", "year"],
            },
            "engines": {
                "type": "array",
                "description": "Optional list of engine IDs overriding the default tiered sweep (duckduckgo, startpage, wikipedia, brave, yandex, tavily).",
                "items": {
                    "type": "string",
                },
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["query"]
    }

    fn narration(&self) -> Narration {
        Narration::Model
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }

    fn concurrent(&self) -> bool {
        true
    }

    fn target(&self, input: &Value) -> Option<String> {
        input["query"].as_str().map(str::to_owned)
    }

    fn permission(&self, _ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        let query = asked(input)?;
        let detail = match parse_engines(input) {
            Some(engines) if !engines.is_empty() => {
                format!("{query} [engines: {}]", engines.join(", "))
            }
            _ => query.to_string(),
        };
        Some(PermissionNeed::new(PermissionKind::FetchUrl, self.name(), "web search").detail(detail))
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let query = parse_query(&input)?;
        let max_results = parse_max_results(&input);
        let time_range = parse_time_range(&input)?;
        let override_engines = parse_engines(&input);

        ctx.check_cancelled()?;

        // Check per-turn query cache before touching the network.
        let guard = if let Some(cache) = &ctx.search_cache {
            let key = cache_key(&query, time_range, override_engines.as_deref());
            match cache.acquire(key, &ctx.cancel).await? {
                CacheAcquire::Hit(cached) => {
                    let engines = if cached.engines_used.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", cached.engines_used.join(", "))
                    };
                    ctx.progress.push(format!(
                        "Reusing cached search results for \"{query}\" ({} sources{engines})\n",
                        cached.count
                    ));
                    let text = format!(
                        "{}\n\n[Cached search result] You already searched for \"{query}\" in this turn. \
                         Reuse the results below, call `WebFetch` on a relevant URL, or refine your query \
                         instead of repeating the same search.\n\n{}",
                        net::UNTRUSTED,
                        cached.body
                    );
                    return Ok(ToolOutput::new(text)
                        .items(cached.count as u32)
                        .truncated(cached.truncated));
                }
                CacheAcquire::Leader(guard) => Some(guard),
            }
        } else {
            None
        };

        let (tier1, tier2) = self.plan_tiers(override_engines.as_deref())?;
        let search_query = SearchQuery::new(query.clone(), max_results, time_range);
        let timeout_secs = self.settings.timeout_secs.max(1);
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);

        ctx.progress
            .push(format!("Searching web: \"{query}\"...\n"));

        let mut attempted: Vec<String> = tier1.iter().map(|e| e.id().to_string()).collect();
        let mut all_outputs: Vec<EngineOutput> = Vec::new();
        let mut all_errors: Vec<(String, EngineError)> = Vec::new();
        let mut had_empty_success = false;
        let mut timed_out = false;

        let t1 = match self
            .run_tier(&tier1, &search_query, deadline, &ctx.cancel)
            .await
        {
            Ok(outcome) => outcome,
            Err(ToolError::Cancelled) => {
                ctx.progress.push("Search cancelled.\n");
                return Err(ToolError::Cancelled);
            }
            Err(err) => return Err(err),
        };
        all_outputs.extend(t1.outputs);
        all_errors.extend(t1.errors);
        had_empty_success |= t1.had_empty_success;
        timed_out |= t1.timed_out;

        let mut ranked = fuse_and_rank(&all_outputs, max_results, self.settings.max_per_host);

        // Tier 2 fallback runs when Tier 1 returned no usable hits and budget remains.
        if ranked.is_empty()
            && !tier2.is_empty()
            && !ctx.cancel.is_cancelled()
            && Instant::now() < deadline
        {
            attempted.extend(tier2.iter().map(|e| e.id().to_string()));
            let t2 = match self
                .run_tier(&tier2, &search_query, deadline, &ctx.cancel)
                .await
            {
                Ok(outcome) => outcome,
                Err(ToolError::Cancelled) => {
                    ctx.progress.push("Search cancelled.\n");
                    return Err(ToolError::Cancelled);
                }
                Err(err) => return Err(err),
            };
            all_outputs.extend(t2.outputs);
            all_errors.extend(t2.errors);
            had_empty_success |= t2.had_empty_success;
            timed_out |= t2.timed_out;
            ranked = fuse_and_rank(&all_outputs, max_results, self.settings.max_per_host);
        }

        if ctx.cancel.is_cancelled() {
            ctx.progress.push("Search cancelled.\n");
            return Err(ToolError::Cancelled);
        }

        if !ranked.is_empty() {
            let engines_used: Vec<String> = {
                let mut set = BTreeSet::new();
                for hit in &ranked {
                    for e in &hit.engines {
                        set.insert(e.clone());
                    }
                }
                set.into_iter().collect()
            };
            let (body, truncated) = format_results(&ranked, self.settings.max_output_chars);
            let count = ranked.len();
            if let Some(guard) = guard {
                guard.commit(CachedSearch {
                    body: body.clone(),
                    count,
                    engines_used: engines_used.clone(),
                    truncated,
                });
            }
            ctx.progress.push(format!(
                "Found {count} sources ({})\n\n{}\n",
                engines_used.join(", "),
                body.trim_end()
            ));
            let text = format!("{}\n\n{body}", net::UNTRUSTED);
            return Ok(ToolOutput::new(text)
                .lines(body.lines().count() as u32)
                .items(count as u32)
                .truncated(truncated));
        }

        if had_empty_success {
            let empty = "No results found.".to_string();
            if let Some(guard) = guard {
                guard.commit(CachedSearch {
                    body: empty.clone(),
                    count: 0,
                    engines_used: attempted,
                    truncated: false,
                });
            }
            ctx.progress.push("No results found.\n");
            let text = format!("{}\n\n{empty}", net::UNTRUSTED);
            return Ok(ToolOutput::new(text).lines(1).items(0));
        }

        if timed_out || Instant::now() >= deadline {
            return Err(ToolError::failed(format!(
                "Search timed out after {timeout_secs}s (engines: {}).",
                attempted.join(", ")
            )));
        }

        let details = all_errors
            .iter()
            .map(|(engine, err)| format!("{engine}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        Err(ToolError::failed_with(
            format!("Web search failed (engines: {}).", attempted.join(", ")),
            if details.is_empty() {
                "no engines returned results".to_string()
            } else {
                details
            },
        ))
    }
}
