//! Modular search engine trait and built-in keyless + optional providers.
//!
//! - **Tier 1 (parallel default):** DuckDuckGo (HTML with Lite fallback) and Startpage.
//! - **Tier 2 (automatic fallback / configurable):** Wikipedia (MediaWiki API),
//!   Brave Search (HTML), optional Yandex (HTML, opt-in via config), and optional
//!   Tavily (only when an API key is already configured or explicitly requested).

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use regex::Regex;
use reqwest::Url;
use serde_json::{json, Value};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::tool::net::decode_html_entities;

use super::http::{AcceptKind, SearchHttp};

/// Optional recency filter forwarded to engines that support it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeRange {
    Day,
    Week,
    Month,
    Year,
}

impl TimeRange {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "day" | "d" => Some(TimeRange::Day),
            "week" | "w" => Some(TimeRange::Week),
            "month" | "m" => Some(TimeRange::Month),
            "year" | "y" => Some(TimeRange::Year),
            _ => None,
        }
    }

    fn ddg_code(self) -> &'static str {
        match self {
            TimeRange::Day => "d",
            TimeRange::Week => "w",
            TimeRange::Month => "m",
            TimeRange::Year => "y",
        }
    }

    fn startpage_code(self) -> &'static str {
        self.ddg_code()
    }

    fn brave_code(self) -> &'static str {
        match self {
            TimeRange::Day => "pd",
            TimeRange::Week => "pw",
            TimeRange::Month => "pm",
            TimeRange::Year => "py",
        }
    }
}

/// Parameters passed to each [`SearchEngine`].
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub query: String,
    pub max_results: usize,
    pub time_range: Option<TimeRange>,
    /// Lightweight language hint (`Some("ru")` when query contains Cyrillic).
    pub lang_hint: Option<String>,
}

impl SearchQuery {
    pub fn new(query: String, max_results: usize, time_range: Option<TimeRange>) -> Self {
        let has_cyrillic = query
            .chars()
            .any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
        SearchQuery {
            query,
            max_results,
            time_range,
            lang_hint: has_cyrillic.then(|| "ru".to_string()),
        }
    }
}

/// Single unmerged search result returned by one engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    /// 1-based position in the engine's own relevance ranking.
    pub rank: usize,
}

/// One engine's collected output passed into RRF fusion.
#[derive(Debug, Clone)]
pub struct EngineOutput {
    pub engine: String,
    pub weight: f64,
    pub hits: Vec<RawHit>,
}

/// Structured engine-level failure.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("search cancelled")]
    Cancelled,
    #[error("timed out")]
    Timeout,
    #[error("HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("rate-limited or challenged (HTTP {status})")]
    Challenge { status: u16 },
    #[error("network error: {0}")]
    Network(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("SSRF blocked: {0}")]
    Ssrf(String),
    #[error("not configured: {0}")]
    NotConfigured(String),
}

/// A pluggable search provider participating in the tiered sweep.
#[async_trait]
pub trait SearchEngine: Send + Sync {
    /// Canonical lowercase engine identifier (`"duckduckgo"`, `"startpage"`, etc.).
    fn id(&self) -> &'static str;

    /// Sweep tier (`1` = primary parallel sweep, `2` = fallback).
    fn tier(&self) -> u8;

    /// Weight applied during Reciprocal Rank Fusion.
    fn weight(&self) -> f64 {
        1.0
    }

    /// Whether this engine participates in default automatic Tier 2 fallback
    /// without being explicitly requested in config or tool parameters.
    fn auto_fallback(&self) -> bool {
        self.tier() == 2
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError>;
}

/// Canonicalizes user/config engine names and common aliases.
pub(crate) fn canonical_engine_name(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "duckduckgo" | "ddg" => Some("duckduckgo"),
        "startpage" | "sp" => Some("startpage"),
        "wikipedia" | "wiki" => Some("wikipedia"),
        "brave" => Some("brave"),
        "yandex" => Some("yandex"),
        "tavily" => Some("tavily"),
        _ => None,
    }
}

/// All recognized canonical engine IDs (for settings validation and error messages).
pub(crate) const KNOWN_ENGINES: &[&str] = &[
    "duckduckgo",
    "startpage",
    "wikipedia",
    "brave",
    "yandex",
    "tavily",
];

/// Builds the default set of search engines.
pub(crate) fn default_engines() -> Vec<Arc<dyn SearchEngine>> {
    vec![
        Arc::new(DuckDuckGoEngine::default()),
        Arc::new(StartpageEngine::default()),
        Arc::new(WikipediaEngine::default()),
        Arc::new(BraveEngine::default()),
        Arc::new(YandexEngine::default()),
        Arc::new(TavilyEngine::default()),
    ]
}

// ---------------------------------------------------------------------------
// Tier 1: DuckDuckGo (HTML + Lite fallback)
// ---------------------------------------------------------------------------

pub struct DuckDuckGoEngine {
    html_base: String,
    lite_base: String,
}

impl Default for DuckDuckGoEngine {
    fn default() -> Self {
        DuckDuckGoEngine {
            html_base: "https://html.duckduckgo.com/html/".to_string(),
            lite_base: "https://lite.duckduckgo.com/lite/".to_string(),
        }
    }
}

impl DuckDuckGoEngine {
    #[cfg(test)]
    pub(crate) fn with_bases(html_base: String, lite_base: String) -> Self {
        DuckDuckGoEngine {
            html_base,
            lite_base,
        }
    }

    fn build_url(&self, base: &str, query: &SearchQuery) -> Result<Url, EngineError> {
        let mut url = Url::parse(base).map_err(|e| EngineError::Parse(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("q", &query.query);
            if let Some(tr) = query.time_range {
                pairs.append_pair("df", tr.ddg_code());
            }
        }
        Ok(url)
    }
}

#[async_trait]
impl SearchEngine for DuckDuckGoEngine {
    fn id(&self) -> &'static str {
        "duckduckgo"
    }

    fn tier(&self) -> u8 {
        1
    }

    fn weight(&self) -> f64 {
        1.0
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let html_url = self.build_url(&self.html_base, query)?;
        let primary_res = http
            .get_text(
                html_url,
                AcceptKind::Html,
                query.lang_hint.as_deref(),
                deadline,
                cancel,
            )
            .await;

        let need_lite = match primary_res {
            Ok(resp) => {
                let hits = parse_ddg_html(&resp.body, query.max_results);
                if !hits.is_empty() || !looks_like_ddg_challenge(&resp.body) {
                    return Ok(hits);
                }
                true
            }
            Err(EngineError::Challenge { .. }) => true,
            Err(err) => return Err(err),
        };

        if need_lite && !cancel.is_cancelled() && Instant::now() < deadline {
            let lite_url = self.build_url(&self.lite_base, query)?;
            let resp = http
                .get_text_fallback(
                    lite_url,
                    AcceptKind::Html,
                    query.lang_hint.as_deref(),
                    deadline,
                    cancel,
                )
                .await?;
            let hits = parse_ddg_lite(&resp.body, query.max_results);
            if hits.is_empty() && looks_like_ddg_challenge(&resp.body) {
                return Err(EngineError::Challenge { status: resp.status });
            }
            return Ok(hits);
        }

        Err(EngineError::Challenge { status: 202 })
    }
}

pub(crate) fn looks_like_ddg_challenge(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("anomaly-modal")
        || lower.contains("bots use duckduckgo")
        || lower.contains("challenge-form")
        || lower.contains("please complete the following challenge")
}

/// Parses `html.duckduckgo.com/html/` search result markup.
pub(crate) fn parse_ddg_html(html: &str, max_results: usize) -> Vec<RawHit> {
    static ANCHOR_RE: OnceLock<Regex> = OnceLock::new();
    static SNIPPET_RE: OnceLock<Regex> = OnceLock::new();

    let anchor_re = ANCHOR_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\b([^>]*\bclass\s*=\s*(?:"[^"]*\bresult__a\b[^"]*"|'[^']*\bresult__a\b[^']*')[^>]*)>(.*?)</a>"#)
            .expect("valid ddg html anchor regex")
    });
    let snippet_re = SNIPPET_RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?:a|div|span)\b[^>]*\bclass\s*=\s*(?:"[^"]*\bresult__snippet\b[^"]*"|'[^']*\bresult__snippet\b[^']*')[^>]*>(.*?)</(?:a|div|span)>"#)
            .expect("valid ddg html snippet regex")
    });

    let anchors: Vec<_> = anchor_re.captures_iter(html).collect();
    let mut hits = Vec::new();

    for (idx, cap) in anchors.iter().enumerate() {
        let full = cap.get(0).expect("group 0 exists");
        // Check a small window preceding the anchor for ad markers (`result--ad`).
        let prefix_start = floor_char_boundary(html, full.start().saturating_sub(320));
        let prefix = &html[prefix_start..full.start()];
        if is_ddg_ad_prefix(prefix) {
            continue;
        }

        let attrs = &cap[1];
        let Some(raw_href) = attr_value(attrs, "href") else {
            continue;
        };
        let Some(url) = unwrap_ddg_url(&raw_href) else {
            continue;
        };
        let title = strip_tags_and_decode(&cap[2]);
        if title.is_empty() {
            continue;
        }

        let next_start = anchors
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map_or(html.len(), |m| m.start());
        let region = &html[full.end()..next_start];
        let snippet = snippet_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .unwrap_or_default();

        hits.push(RawHit {
            title,
            url,
            snippet,
            rank: hits.len() + 1,
        });
        if hits.len() >= max_results {
            break;
        }
    }

    hits
}

/// Parses `lite.duckduckgo.com/lite/` table markup.
pub(crate) fn parse_ddg_lite(html: &str, max_results: usize) -> Vec<RawHit> {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static SNIPPET_RE: OnceLock<Regex> = OnceLock::new();

    let link_re = LINK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\b([^>]*\bclass\s*=\s*(?:"[^"]*\bresult-link\b[^"]*"|'[^']*\bresult-link\b[^']*')[^>]*)>(.*?)</a>"#)
            .expect("valid ddg lite link regex")
    });
    let snippet_re = SNIPPET_RE.get_or_init(|| {
        Regex::new(r#"(?is)<td\b[^>]*\bclass\s*=\s*(?:"[^"]*\bresult-snippet\b[^"]*"|'[^']*\bresult-snippet\b[^']*')[^>]*>(.*?)</td>"#)
            .expect("valid ddg lite snippet regex")
    });

    let anchors: Vec<_> = link_re.captures_iter(html).collect();
    let mut hits = Vec::new();

    for (idx, cap) in anchors.iter().enumerate() {
        let full = cap.get(0).expect("group 0 exists");
        let prefix_start = floor_char_boundary(html, full.start().saturating_sub(240));
        let prefix = &html[prefix_start..full.start()];
        if is_ddg_ad_prefix(prefix) {
            continue;
        }

        let Some(raw_href) = attr_value(&cap[1], "href") else {
            continue;
        };
        let Some(url) = unwrap_ddg_url(&raw_href) else {
            continue;
        };
        let title = strip_tags_and_decode(&cap[2]);
        if title.is_empty() {
            continue;
        }

        let next_start = anchors
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map_or(html.len(), |m| m.start());
        let region = &html[full.end()..next_start];
        let snippet = snippet_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .unwrap_or_default();

        hits.push(RawHit {
            title,
            url,
            snippet,
            rank: hits.len() + 1,
        });
        if hits.len() >= max_results {
            break;
        }
    }

    hits
}

fn is_ddg_ad_prefix(prefix: &str) -> bool {
    // Only inspect the innermost recent result container before the anchor.
    let tail = prefix
        .rfind("<div")
        .or_else(|| prefix.rfind("<tr"))
        .map_or(prefix, |i| &prefix[i..]);
    let lower = tail.to_ascii_lowercase();
    lower.contains("result--ad") || lower.contains("badge--ad") || lower.contains("result-sponsored")
}

/// Unwraps DuckDuckGo redirect URLs (`//duckduckgo.com/l/?uddg=...`) and drops ad click URLs.
pub(crate) fn unwrap_ddg_url(raw: &str) -> Option<String> {
    let decoded = decode_html_entities(raw.trim());
    if decoded.is_empty() {
        return None;
    }
    let normalized = if decoded.starts_with("//") {
        format!("https:{decoded}")
    } else if decoded.starts_with('/') {
        format!("https://duckduckgo.com{decoded}")
    } else {
        decoded
    };

    let parsed = Url::parse(&normalized).ok()?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if host == "duckduckgo.com" || host.ends_with(".duckduckgo.com") {
        if parsed.path().starts_with("/y.js")
            || parsed.query().is_some_and(|q| q.contains("ad_provider="))
        {
            return None;
        }
        if let Some((_, target)) = parsed.query_pairs().find(|(k, _)| k == "uddg") {
            let target = target.trim();
            if target.starts_with("http://") || target.starts_with("https://") {
                return Some(target.to_string());
            }
        }
        return None;
    }

    matches!(parsed.scheme(), "http" | "https").then(|| parsed.into())
}

// ---------------------------------------------------------------------------
// Tier 1: Startpage (Google index without API key)
// ---------------------------------------------------------------------------

pub struct StartpageEngine {
    base_url: String,
}

impl Default for StartpageEngine {
    fn default() -> Self {
        StartpageEngine {
            base_url: "https://www.startpage.com/sp/search".to_string(),
        }
    }
}

impl StartpageEngine {
    #[cfg(test)]
    pub(crate) fn with_base(base_url: String) -> Self {
        StartpageEngine { base_url }
    }

    fn build_url(&self, query: &SearchQuery) -> Result<Url, EngineError> {
        let mut url = Url::parse(&self.base_url).map_err(|e| EngineError::Parse(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("query", &query.query);
            pairs.append_pair("cat", "web");
            if let Some(tr) = query.time_range {
                pairs.append_pair("with_date", tr.startpage_code());
            }
        }
        Ok(url)
    }
}

#[async_trait]
impl SearchEngine for StartpageEngine {
    fn id(&self) -> &'static str {
        "startpage"
    }

    fn tier(&self) -> u8 {
        1
    }

    fn weight(&self) -> f64 {
        1.1
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let url = self.build_url(query)?;
        let resp = http
            .get_text(
                url.clone(),
                AcceptKind::Html,
                query.lang_hint.as_deref(),
                deadline,
                cancel,
            )
            .await?;

        let hits = parse_startpage_html(&resp.body, query.max_results);
        if !hits.is_empty() || !looks_like_startpage_challenge(&resp.body) {
            return Ok(hits);
        }

        // Startpage occasionally serves a soft captcha page with HTTP 200; retry
        // once on the fallback transport if budget allows.
        if !cancel.is_cancelled() && Instant::now() < deadline {
            let fallback = http
                .get_text_fallback(
                    url,
                    AcceptKind::Html,
                    query.lang_hint.as_deref(),
                    deadline,
                    cancel,
                )
                .await?;
            let hits = parse_startpage_html(&fallback.body, query.max_results);
            if !hits.is_empty() || !looks_like_startpage_challenge(&fallback.body) {
                return Ok(hits);
            }
        }

        Err(EngineError::Challenge { status: resp.status })
    }
}

pub(crate) fn looks_like_startpage_challenge(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("sp-captcha")
        || lower.contains("verify you are human")
        || lower.contains("unusual traffic from your")
}

/// Parses Startpage HTML across both classic (`w-gl__result-title` / `w-gl__description`)
/// and newer (`result-title` / `result-link` / `description`) markup layouts.
pub(crate) fn parse_startpage_html(html: &str, max_results: usize) -> Vec<RawHit> {
    static TITLE_LINK_RE: OnceLock<Regex> = OnceLock::new();
    static DESC_RE: OnceLock<Regex> = OnceLock::new();

    let title_link_re = TITLE_LINK_RE.get_or_init(|| {
        Regex::new(
            r#"(?is)<a\b([^>]*\bclass\s*=\s*(?:"[^"]*\b(?:w-gl__result-title|result-title|result-link)\b[^"]*"|'[^']*\b(?:w-gl__result-title|result-title|result-link)\b[^']*')[^>]*)>(.*?)</a>"#,
        )
        .expect("valid startpage title link regex")
    });
    let desc_re = DESC_RE.get_or_init(|| {
        Regex::new(
            r#"(?is)<(?:p|div)\b[^>]*\bclass\s*=\s*(?:"[^"]*\b(?:w-gl__description|description)\b[^"]*"|'[^']*\b(?:w-gl__description|description)\b[^']*')[^>]*>(.*?)</(?:p|div)>"#,
        )
        .expect("valid startpage desc regex")
    });

    let anchors: Vec<_> = title_link_re.captures_iter(html).collect();
    let mut hits = Vec::new();
    let mut seen_urls = std::collections::HashSet::new();

    for (idx, cap) in anchors.iter().enumerate() {
        let full = cap.get(0).expect("group 0 exists");
        let attrs = &cap[1];
        let class = attr_value(attrs, "class")
            .unwrap_or_default()
            .to_ascii_lowercase();
        // Skip URL-only duplicate links (`w-gl__result-url`) or anonymous view links.
        if class.contains("w-gl__result-url")
            || class.contains("anonymous")
            || class.contains("ad-link")
            || class.contains("sponsored")
        {
            continue;
        }
        let prefix_start = floor_char_boundary(html, full.start().saturating_sub(260));
        let prefix = &html[prefix_start..full.start()];
        let prefix_tail = prefix.rfind("<div").map_or(prefix, |i| &prefix[i..]).to_ascii_lowercase();
        if prefix_tail.contains("sponsored") || prefix_tail.contains("w-gl__ad") {
            continue;
        }

        let Some(raw_href) = attr_value(attrs, "href") else {
            continue;
        };
        let href = decode_html_entities(raw_href.trim());
        let Ok(parsed) = Url::parse(&href) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            continue;
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if host == "startpage.com" || host.ends_with(".startpage.com") {
            continue;
        }

        let title = strip_tags_and_decode(&cap[2]);
        // Skip bare display-URL links when Startpage emits both a URL anchor and a title anchor.
        if title.is_empty() || title == href {
            continue;
        }
        if !seen_urls.insert(href.clone()) {
            continue;
        }

        let next_start = anchors
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map_or(html.len(), |m| m.start());
        let region = &html[full.end()..next_start];
        let snippet = desc_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .unwrap_or_default();

        hits.push(RawHit {
            title,
            url: href,
            snippet,
            rank: hits.len() + 1,
        });
        if hits.len() >= max_results {
            break;
        }
    }

    hits
}

// ---------------------------------------------------------------------------
// Tier 2: Wikipedia (MediaWiki Search API / OpenSearch)
// ---------------------------------------------------------------------------

pub struct WikipediaEngine {
    en_api: String,
    ru_api: String,
}

impl Default for WikipediaEngine {
    fn default() -> Self {
        WikipediaEngine {
            en_api: "https://en.wikipedia.org/w/api.php".to_string(),
            ru_api: "https://ru.wikipedia.org/w/api.php".to_string(),
        }
    }
}

impl WikipediaEngine {
    #[cfg(test)]
    pub(crate) fn with_api(api: String) -> Self {
        WikipediaEngine {
            en_api: api.clone(),
            ru_api: api,
        }
    }
}

#[async_trait]
impl SearchEngine for WikipediaEngine {
    fn id(&self) -> &'static str {
        "wikipedia"
    }

    fn tier(&self) -> u8 {
        2
    }

    fn weight(&self) -> f64 {
        0.85
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let (base, lang) = if query.lang_hint.as_deref() == Some("ru") {
            (&self.ru_api, "ru")
        } else {
            (&self.en_api, "en")
        };
        let mut url = Url::parse(base).map_err(|e| EngineError::Parse(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("action", "query");
            pairs.append_pair("list", "search");
            pairs.append_pair("format", "json");
            pairs.append_pair("utf8", "1");
            pairs.append_pair("srlimit", &query.max_results.clamp(1, 20).to_string());
            pairs.append_pair("srsearch", &query.query);
        }

        let resp = http
            .get_text(
                url,
                AcceptKind::Json,
                query.lang_hint.as_deref(),
                deadline,
                cancel,
            )
            .await?;

        parse_wikipedia_json(&resp.body, lang, query.max_results)
    }
}

pub(crate) fn parse_wikipedia_json(
    body: &str,
    lang: &str,
    max_results: usize,
) -> Result<Vec<RawHit>, EngineError> {
    let parsed: Value =
        serde_json::from_str(body).map_err(|e| EngineError::Parse(format!("wikipedia JSON: {e}")))?;

    // Standard MediaWiki Search API format: `{"query":{"search":[...]}}`.
    if let Some(items) = parsed.pointer("/query/search").and_then(Value::as_array) {
        let mut hits = Vec::new();
        for item in items.iter().take(max_results) {
            let Some(title) = item["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let snippet = item["snippet"]
                .as_str()
                .map(strip_tags_and_decode)
                .unwrap_or_default();
            let slug = title.replace(' ', "_");
            let mut page_url = Url::parse(&format!("https://{lang}.wikipedia.org/wiki/"))
                .map_err(|e| EngineError::Parse(e.to_string()))?;
            if let Ok(mut segs) = page_url.path_segments_mut() {
                segs.pop_if_empty().push(&slug);
            }
            hits.push(RawHit {
                title: title.to_string(),
                url: page_url.into(),
                snippet,
                rank: hits.len() + 1,
            });
        }
        return Ok(hits);
    }

    // OpenSearch JSON tuple format: `[query, [titles], [descriptions], [urls]]`.
    if let Some(arr) = parsed.as_array() {
        if arr.len() >= 4 {
            let titles = arr[1].as_array();
            let descs = arr[2].as_array();
            let urls = arr[3].as_array();
            if let (Some(titles), Some(urls)) = (titles, urls) {
                let mut hits = Vec::new();
                for i in 0..titles.len().min(urls.len()).min(max_results) {
                    let Some(title) = titles[i].as_str().filter(|s| !s.trim().is_empty()) else {
                        continue;
                    };
                    let Some(url) = urls[i].as_str().filter(|s| s.starts_with("http")) else {
                        continue;
                    };
                    let snippet = descs
                        .and_then(|d| d.get(i))
                        .and_then(Value::as_str)
                        .map(strip_tags_and_decode)
                        .unwrap_or_default();
                    hits.push(RawHit {
                        title: title.trim().to_string(),
                        url: url.trim().to_string(),
                        snippet,
                        rank: hits.len() + 1,
                    });
                }
                return Ok(hits);
            }
        }
    }

    Ok(Vec::new())
}

// ---------------------------------------------------------------------------
// Tier 2: Brave Search (keyless HTML fallback)
// ---------------------------------------------------------------------------

pub struct BraveEngine {
    base_url: String,
}

impl Default for BraveEngine {
    fn default() -> Self {
        BraveEngine {
            base_url: "https://search.brave.com/search".to_string(),
        }
    }
}

#[async_trait]
impl SearchEngine for BraveEngine {
    fn id(&self) -> &'static str {
        "brave"
    }

    fn tier(&self) -> u8 {
        2
    }

    fn weight(&self) -> f64 {
        0.95
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let mut url = Url::parse(&self.base_url).map_err(|e| EngineError::Parse(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("q", &query.query);
            pairs.append_pair("source", "web");
            if let Some(tr) = query.time_range {
                pairs.append_pair("tf", tr.brave_code());
            }
        }
        let resp = http
            .get_text(
                url,
                AcceptKind::Html,
                query.lang_hint.as_deref(),
                deadline,
                cancel,
            )
            .await?;
        Ok(parse_brave_html(&resp.body, query.max_results))
    }
}

pub(crate) fn parse_brave_html(html: &str, max_results: usize) -> Vec<RawHit> {
    static BLOCK_RE: OnceLock<Regex> = OnceLock::new();
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static DESC_RE: OnceLock<Regex> = OnceLock::new();

    let block_re = BLOCK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<div\b[^>]*data-type\s*=\s*["']web["'][^>]*>"#)
            .expect("valid brave block regex")
    });
    let link_re = LINK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\b([^>]*href\s*=\s*(?:"https?://[^"]+"|'https?://[^']+')[^>]*)>(.*?)</a>"#)
            .expect("valid brave link regex")
    });
    let title_re = TITLE_RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?:div|span|h2|h3)\b[^>]*class\s*=\s*(?:"[^"]*\b(?:title|search-snippet-title)\b[^"]*"|'[^']*\b(?:title|search-snippet-title)\b[^']*')[^>]*>(.*?)</(?:div|span|h2|h3)>"#)
            .expect("valid brave title regex")
    });
    let desc_re = DESC_RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?:div|p)\b[^>]*class\s*=\s*(?:"[^"]*\b(?:snippet-description|content)\b[^"]*"|'[^']*\b(?:snippet-description|content)\b[^']*')[^>]*>(.*?)</(?:div|p)>"#)
            .expect("valid brave desc regex")
    });

    let starts: Vec<usize> = block_re.find_iter(html).map(|m| m.start()).collect();
    let mut hits = Vec::new();
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(html.len());
        let region = &html[start..end];
        let Some(link_cap) = link_re.captures(region) else {
            continue;
        };
        let Some(raw_href) = attr_value(&link_cap[1], "href") else {
            continue;
        };
        let href = decode_html_entities(raw_href.trim());
        if href.contains("search.brave.com") {
            continue;
        }
        let title = title_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| strip_tags_and_decode(&link_cap[2]));
        if title.is_empty() {
            continue;
        }
        let snippet = desc_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .unwrap_or_default();
        hits.push(RawHit {
            title,
            url: href,
            snippet,
            rank: hits.len() + 1,
        });
        if hits.len() >= max_results {
            break;
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// Tier 2 (opt-in via config/engines): Yandex HTML
// ---------------------------------------------------------------------------

pub struct YandexEngine {
    base_url: String,
}

impl Default for YandexEngine {
    fn default() -> Self {
        YandexEngine {
            base_url: "https://yandex.com/search/".to_string(),
        }
    }
}

#[async_trait]
impl SearchEngine for YandexEngine {
    fn id(&self) -> &'static str {
        "yandex"
    }

    fn tier(&self) -> u8 {
        2
    }

    fn weight(&self) -> f64 {
        0.95
    }

    fn auto_fallback(&self) -> bool {
        // Yandex frequently serves SmartCaptcha to automated clients; keep it
        // opt-in via `.yaca/settings.json` (`webSearch.engines`) or tool `engines`.
        false
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let mut url = Url::parse(&self.base_url).map_err(|e| EngineError::Parse(e.to_string()))?;
        url.query_pairs_mut().append_pair("text", &query.query);
        let resp = http
            .get_text(
                url,
                AcceptKind::Html,
                query.lang_hint.as_deref(),
                deadline,
                cancel,
            )
            .await?;
        let lower = resp.body.to_ascii_lowercase();
        if lower.contains("smartcaptcha") || lower.contains("showcaptcha") {
            return Err(EngineError::Challenge { status: resp.status });
        }
        Ok(parse_yandex_html(&resp.body, query.max_results))
    }
}

pub(crate) fn parse_yandex_html(html: &str, max_results: usize) -> Vec<RawHit> {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static DESC_RE: OnceLock<Regex> = OnceLock::new();

    let link_re = LINK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\b([^>]*\bclass\s*=\s*(?:"[^"]*\bOrganicTitle-Link\b[^"]*"|'[^']*\bOrganicTitle-Link\b[^']*')[^>]*)>(.*?)</a>"#)
            .expect("valid yandex link regex")
    });
    let desc_re = DESC_RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?:span|div)\b[^>]*\bclass\s*=\s*(?:"[^"]*\b(?:OrganicTextContentSpan|TextContainer)\b[^"]*"|'[^']*\b(?:OrganicTextContentSpan|TextContainer)\b[^']*')[^>]*>(.*?)</(?:span|div)>"#)
            .expect("valid yandex desc regex")
    });

    let anchors: Vec<_> = link_re.captures_iter(html).collect();
    let mut hits = Vec::new();
    for (idx, cap) in anchors.iter().enumerate() {
        let full = cap.get(0).expect("group 0 exists");
        let Some(raw_href) = attr_value(&cap[1], "href") else {
            continue;
        };
        let href = decode_html_entities(raw_href.trim());
        if !href.starts_with("http://") && !href.starts_with("https://") {
            continue;
        }
        let title = strip_tags_and_decode(&cap[2]);
        if title.is_empty() {
            continue;
        }
        let next_start = anchors
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map_or(html.len(), |m| m.start());
        let region = &html[full.end()..next_start];
        let snippet = desc_re
            .captures(region)
            .map(|c| strip_tags_and_decode(&c[1]))
            .unwrap_or_default();
        hits.push(RawHit {
            title,
            url: href,
            snippet,
            rank: hits.len() + 1,
        });
        if hits.len() >= max_results {
            break;
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// Tier 2 (optional when key is configured): Tavily
// ---------------------------------------------------------------------------

type KeyLookup = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct TavilyEngine {
    endpoint: String,
    lookup: KeyLookup,
}

impl Default for TavilyEngine {
    fn default() -> Self {
        TavilyEngine {
            endpoint: "https://api.tavily.com".to_string(),
            lookup: Arc::new(crate::secrets::tavily_key),
        }
    }
}

#[async_trait]
impl SearchEngine for TavilyEngine {
    fn id(&self) -> &'static str {
        "tavily"
    }

    fn tier(&self) -> u8 {
        2
    }

    fn weight(&self) -> f64 {
        1.15
    }

    fn auto_fallback(&self) -> bool {
        // Participate in automatic Tier 2 fallback only when the user actually
        // stored a Tavily key; never require or fail on a missing key.
        (self.lookup)()
            .is_some_and(|k| !k.trim().is_empty())
    }

    async fn search(
        &self,
        http: &SearchHttp,
        query: &SearchQuery,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        let Some(key) = (self.lookup)().filter(|k| !k.trim().is_empty()) else {
            return Err(EngineError::NotConfigured(
                "Tavily API key is not configured".into(),
            ));
        };
        let url = Url::parse(&format!("{}/search", self.endpoint.trim_end_matches('/')))
            .map_err(|e| EngineError::Parse(e.to_string()))?;
        let payload = json!({
            "query": query.query,
            "max_results": query.max_results.clamp(1, 20),
        });
        let resp = http.post_json(url, &key, &payload, deadline, cancel).await?;
        let parsed: Value = serde_json::from_str(&resp.body)
            .map_err(|e| EngineError::Parse(format!("Tavily JSON: {e}")))?;
        let results = parsed["results"].as_array().cloned().unwrap_or_default();
        let mut hits = Vec::new();
        for item in results.into_iter().take(query.max_results) {
            let Some(url) = item["url"].as_str().filter(|u| !u.trim().is_empty()) else {
                continue;
            };
            let title = item["title"]
                .as_str()
                .map(strip_tags_and_decode)
                .unwrap_or_default();
            let snippet = item["content"]
                .as_str()
                .map(strip_tags_and_decode)
                .unwrap_or_default();
            hits.push(RawHit {
                title,
                url: url.trim().to_string(),
                snippet,
                rank: hits.len() + 1,
            });
        }
        Ok(hits)
    }
}

// ---------------------------------------------------------------------------
// Shared HTML attribute & text helpers
// ---------------------------------------------------------------------------

/// Extracts an HTML attribute's value (double-quoted, single-quoted, or unquoted).
pub(crate) fn attr_value(attrs: &str, name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let k_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &attrs[k_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let slice = &attrs[v_start..i];
                if i < bytes.len() {
                    i += 1;
                }
                Some(slice)
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                Some(&attrs[v_start..i])
            }
        } else {
            None
        };
        if key.eq_ignore_ascii_case(name) {
            return val.map(str::to_string);
        }
    }
    None
}

/// Removes HTML tags, decodes entities, and collapses whitespace into one clean line.
///
/// Inline formatting tags (`<b>`, `<span>`, `<em>`, etc.) are stripped without
/// inserting spaces so `<b>Tokio</b>.` stays `Tokio.`; block/break tags become spaces.
pub(crate) fn strip_tags_and_decode(html: &str) -> String {
    static BLOCK_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static ANY_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let block_re = BLOCK_TAG_RE.get_or_init(|| {
        Regex::new(r"(?is)</?(?:br|p|div|li|tr|td|th|h[1-6]|section|article|blockquote)\b[^>]*>")
            .expect("valid block tag regex")
    });
    let any_re =
        ANY_TAG_RE.get_or_init(|| Regex::new(r"(?s)<[^>]*>").expect("valid tag strip regex"));
    let spaced = block_re.replace_all(html, " ");
    let stripped = any_re.replace_all(&spaced, "");
    let decoded = decode_html_entities(&stripped);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}
