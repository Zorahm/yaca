//! URL canonicalization, deduplication, and Reciprocal Rank Fusion (RRF) for `WebSearch`.

use std::collections::{HashMap, HashSet};

use reqwest::Url;

use super::engines::EngineOutput;

/// Standard RRF damping constant (`k = 60`).
pub(crate) const RRF_K: f64 = 60.0;

/// Tracking parameters stripped during URL canonicalization so the same page
/// returned by two engines with different click/campaign tags collapses to one hit.
const TRACKING_PARAMS: &[&str] = &[
    "fbclid",
    "gclid",
    "gbraid",
    "wbraid",
    "dclid",
    "yclid",
    "ysclid",
    "msclkid",
    "ttclid",
    "twclid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "igshid",
    "si",
    "ref",
    "ref_src",
    "ref_url",
    "spm",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "oly_enc_id",
    "oly_anon_id",
    "vero_id",
    "zanpid",
    "wickedid",
    "rb_clickid",
    "s_cid",
];

/// A merged, ranked search result ready for formatting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RankedHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub score: f64,
    pub engines: Vec<String>,
}

/// Normalizes a search query for per-turn deduplication: trims, collapses
/// whitespace runs to single spaces, and lowercases.
pub(crate) fn normalize_query(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Returns `true` if `key` is a known tracking/campaign query parameter.
fn is_tracking_param(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.starts_with("utm_") || TRACKING_PARAMS.contains(&lower.as_str())
}

/// Canonicalizes a web URL before deduplication:
/// - allows only `http` and `https` with a non-empty host;
/// - lowercases scheme and host;
/// - drops default ports (`:80`, `:443`);
/// - removes `#fragment`;
/// - strips trailing `/` except for the root path `/`;
/// - strips common tracking query parameters (`utm_*`, `fbclid`, `gclid`, `yclid`, `ref`, etc.).
pub(crate) fn canonicalize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut url = Url::parse(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if url.host_str().is_none_or(str::is_empty) {
        return None;
    }

    // `Url::set_port(None)` removes explicit default ports; `Url` already
    // omits default ports on serialization, and we enforce it explicitly.
    let default_port = match url.scheme() {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    };
    if url.port() == default_port {
        let _ = url.set_port(None);
    }

    url.set_fragment(None);

    // Strip trailing slashes on non-root paths while preserving `/` for root.
    let path = url.path().to_string();
    if path.len() > 1 && path.ends_with('/') {
        let stripped = path.trim_end_matches('/');
        let next_path = if stripped.is_empty() { "/" } else { stripped };
        url.set_path(next_path);
    }

    // Filter out tracking query parameters while keeping meaningful parameters in order.
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        let mut pairs = url.query_pairs_mut();
        pairs.clear();
        for (k, v) in kept {
            pairs.append_pair(&k, &v);
        }
    }

    Some(url.into())
}

/// Grouping key for `max_per_host` limiting: lowercased host with leading `www.` removed.
pub(crate) fn host_key(canonical_url: &str) -> String {
    let Ok(url) = Url::parse(canonical_url) else {
        return String::new();
    };
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

struct Candidate {
    url: String,
    title: String,
    snippet: String,
    score: f64,
    best_rank: usize,
    first_seen: usize,
    engines: Vec<String>,
}

/// Merges hits across search engines with weighted Reciprocal Rank Fusion (`k = 60`),
/// preserving real engine relevance order and enforcing an optional `max_per_host` cap
/// (`0` disables per-host capping).
pub(crate) fn fuse_and_rank(
    outputs: &[EngineOutput],
    max_results: usize,
    max_per_host: usize,
) -> Vec<RankedHit> {
    if max_results == 0 {
        return Vec::new();
    }

    let mut merged: HashMap<String, Candidate> = HashMap::new();
    let mut seen_counter = 0usize;

    for output in outputs {
        let weight = if output.weight.is_finite() && output.weight > 0.0 {
            output.weight
        } else {
            1.0
        };
        // A single engine may never double-vote for the same canonical URL.
        let mut seen_in_engine: HashSet<String> = HashSet::new();

        for (idx, hit) in output.hits.iter().enumerate() {
            let Some(canonical) = canonicalize_url(&hit.url) else {
                continue;
            };
            if !seen_in_engine.insert(canonical.clone()) {
                continue;
            }
            let rank = if hit.rank > 0 { hit.rank } else { idx + 1 };
            let contribution = weight / (RRF_K + rank as f64);

            let title = clean_field(&hit.title);
            let snippet = clean_field(&hit.snippet);

            match merged.get_mut(&canonical) {
                Some(entry) => {
                    entry.score += contribution;
                    entry.best_rank = entry.best_rank.min(rank);
                    if !entry.engines.iter().any(|e| e == &output.engine) {
                        entry.engines.push(output.engine.clone());
                    }
                    if should_replace_text(&entry.title, &title) {
                        entry.title = title;
                    }
                    if snippet.chars().count() > entry.snippet.chars().count() {
                        entry.snippet = snippet;
                    }
                }
                None => {
                    let order = seen_counter;
                    seen_counter += 1;
                    merged.insert(
                        canonical.clone(),
                        Candidate {
                            url: canonical,
                            title,
                            snippet,
                            score: contribution,
                            best_rank: rank,
                            first_seen: order,
                            engines: vec![output.engine.clone()],
                        },
                    );
                }
            }
        }
    }

    let mut ranked: Vec<Candidate> = merged.into_values().collect();
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.best_rank.cmp(&b.best_rank))
            .then_with(|| a.first_seen.cmp(&b.first_seen))
    });

    let mut per_host: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(max_results.min(ranked.len()));
    for candidate in ranked {
        if max_per_host > 0 {
            let host = host_key(&candidate.url);
            let count = per_host.entry(host).or_insert(0);
            if *count >= max_per_host {
                continue;
            }
            *count += 1;
        }
        let title = if candidate.title.is_empty() {
            candidate.url.clone()
        } else {
            candidate.title
        };
        out.push(RankedHit {
            title,
            url: candidate.url,
            snippet: candidate.snippet,
            score: candidate.score,
            engines: candidate.engines,
        });
        if out.len() >= max_results {
            break;
        }
    }

    out
}

/// Counts how many unique results would survive canonicalization and `max_per_host`
/// across the currently collected engine outputs (used for early cancellation).
pub(crate) fn count_usable_unique(outputs: &[EngineOutput], max_per_host: usize) -> usize {
    let mut urls: HashSet<String> = HashSet::new();
    let mut per_host: HashMap<String, usize> = HashMap::new();
    let mut usable = 0usize;

    for output in outputs {
        for hit in &output.hits {
            let Some(canonical) = canonicalize_url(&hit.url) else {
                continue;
            };
            if !urls.insert(canonical.clone()) {
                continue;
            }
            if max_per_host > 0 {
                let host = host_key(&canonical);
                let count = per_host.entry(host).or_insert(0);
                if *count >= max_per_host {
                    continue;
                }
                *count += 1;
            }
            usable += 1;
        }
    }
    usable
}

fn clean_field(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn should_replace_text(current: &str, candidate: &str) -> bool {
    if candidate.is_empty() {
        return false;
    }
    if current.is_empty() {
        return true;
    }
    // Prefer an actual human title over a raw URL placeholder.
    let current_is_url = current.starts_with("http://") || current.starts_with("https://");
    let candidate_is_url = candidate.starts_with("http://") || candidate.starts_with("https://");
    current_is_url && !candidate_is_url
}
