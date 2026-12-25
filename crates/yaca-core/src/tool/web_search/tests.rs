//! Offline unit tests for keyless `WebSearch` plus an `#[ignore]` live smoke test.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::Instant as TokioInstant;
use tokio_util::sync::CancellationToken;

use crate::event::AgentEvent;
use crate::permission::{PermissionKind, ScopeKey};
use crate::settings::WebSearchSettings;
use crate::testutil::TempDir;
use crate::tool::tests_support::{ctx_for, ctx_with_events};
use crate::tool::web_search::engines::{
    parse_brave_html, parse_ddg_html, parse_ddg_lite, parse_startpage_html, parse_wikipedia_json,
    unwrap_ddg_url, DuckDuckGoEngine, EngineError, EngineOutput, RawHit, SearchEngine, SearchQuery,
    StartpageEngine, WikipediaEngine,
};
use crate::tool::web_search::http::{AcceptKind, ProxyEnv, SearchHttp, TransportKind};
use crate::tool::web_search::rank::{canonicalize_url, fuse_and_rank, normalize_query};
use crate::tool::web_search::{TurnSearchCache, WebSearch};
use crate::tool::{net, Tool};
use crate::workspace::Workspace;
use crate::ToolError;

fn http_response(status: &str, content_type: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut out = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\n");
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    out
}

async fn serve_sequence(responses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorder = seen.clone();

    tokio::spawn(async move {
        let mut iter = responses.into_iter();
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            recorder.lock().unwrap().push(req);
            let Some(resp) = iter.next() else {
                return;
            };
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    (format!("http://{addr}"), seen)
}

const SAMPLE_DDG_HTML: &str = r#"<!doctype html>
<html><body>
<div class="result result--ad results_links">
  <a class="result__a" href="//duckduckgo.com/y.js?ad_provider=bing&u3=https%3A%2F%2Fad.example">Sponsored Ad</a>
  <a class="result__snippet">Buy stuff now</a>
</div>
<div class="result results_links results_links_deep web-result">
  <h2 class="result__title">
    <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F&amp;rut=abc">The <b>Rust</b> Programming Language &amp; Book</a>
  </h2>
  <a class="result__snippet" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F">Official guide to <b>Rust</b> ownership &amp; borrowing.</a>
</div>
<div class="result results_links results_links_deep web-result">
  <h2 class="result__title">
    <a rel="nofollow" class="result__a" href="https://tokio.rs/tokio/tutorial?utm_source=ddg#intro">Tokio Tutorial</a>
  </h2>
  <div class="result__snippet">Asynchronous runtime for Rust &#39;fast&#39; I/O.</div>
</div>
</body></html>"#;

const SAMPLE_DDG_LITE: &str = r#"<!doctype html>
<html><body><table>
<tr><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fcrates.io%2Fcrates%2Freqwest" class='result-link'>reqwest - crates.io</a></td></tr>
<tr><td class='result-snippet'>Higher level HTTP client library for Rust.</td></tr>
</table></body></html>"#;

const SAMPLE_STARTPAGE_HTML: &str = r#"<!doctype html>
<html><body>
<div class="w-gl__result sponsored">
  <a class="w-gl__result-title" href="https://ads.example.com/promo"><h3>Buy Now</h3></a>
  <p class="w-gl__description">Ad text</p>
</div>
<div class="w-gl__result">
  <a class="w-gl__result-url" href="https://tokio.rs/tokio/tutorial">https://tokio.rs/tokio/tutorial</a>
  <a class="w-gl__result-title result-link" href="https://tokio.rs/tokio/tutorial?fbclid=12345"><h3>Tokio — An asynchronous Rust runtime</h3></a>
  <p class="w-gl__description">Write reliable network applications with <b>Tokio</b>.</p>
</div>
<div class="result">
  <a class="result-title result-link" href="https://docs.rs/tokio/latest/tokio/"><h2 class="wgl-title">tokio - Rust Docs</h2></a>
  <p class="description">API documentation for the Rust &amp; Tokio crate.</p>
</div>
<div class="result">
  <a class="result-link" href="https://www.startpage.com/privacy-please/">Privacy Policy</a>
</div>
</body></html>"#;

const SAMPLE_WIKIPEDIA_JSON: &str = r#"{
  "query": {
    "search": [
      {
        "title": "Rust (programming language)",
        "pageid": 29414838,
        "snippet": "<span class=\"searchmatch\">Rust</span> is a general-purpose programming language emphasizing performance &amp; safety."
      }
    ]
  }
}"#;

// ---------------------------------------------------------------------------
// 1. HTML / JSON parsing
// ---------------------------------------------------------------------------

#[test]
fn parses_duckduckgo_html_unwrapping_redirects_and_skipping_ads() {
    let hits = parse_ddg_html(SAMPLE_DDG_HTML, 10);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!(hits[0].rank, 1);
    assert_eq!(hits[0].title, "The Rust Programming Language & Book");
    assert_eq!(hits[0].url, "https://doc.rust-lang.org/book/");
    assert_eq!(
        hits[0].snippet,
        "Official guide to Rust ownership & borrowing."
    );

    assert_eq!(hits[1].rank, 2);
    assert_eq!(hits[1].title, "Tokio Tutorial");
    assert_eq!(hits[1].url, "https://tokio.rs/tokio/tutorial?utm_source=ddg#intro");
    assert_eq!(hits[1].snippet, "Asynchronous runtime for Rust 'fast' I/O.");
}

#[test]
fn parses_duckduckgo_lite_markup() {
    let hits = parse_ddg_lite(SAMPLE_DDG_LITE, 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "reqwest - crates.io");
    assert_eq!(hits[0].url, "https://crates.io/crates/reqwest");
    assert_eq!(hits[0].snippet, "Higher level HTTP client library for Rust.");
    assert!(unwrap_ddg_url("//duckduckgo.com/y.js?ad_provider=x").is_none());
}

#[test]
fn parses_startpage_classic_and_modern_layouts_skipping_ads_and_internal_links() {
    let hits = parse_startpage_html(SAMPLE_STARTPAGE_HTML, 10);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!(hits[0].title, "Tokio — An asynchronous Rust runtime");
    assert_eq!(hits[0].url, "https://tokio.rs/tokio/tutorial?fbclid=12345");
    assert_eq!(
        hits[0].snippet,
        "Write reliable network applications with Tokio."
    );
    assert_eq!(hits[1].title, "tokio - Rust Docs");
    assert_eq!(hits[1].url, "https://docs.rs/tokio/latest/tokio/");
    assert_eq!(
        hits[1].snippet,
        "API documentation for the Rust & Tokio crate."
    );
}

#[test]
fn parses_wikipedia_mediawiki_and_opensearch_json() {
    let hits = parse_wikipedia_json(SAMPLE_WIKIPEDIA_JSON, "en", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Rust (programming language)");
    assert_eq!(
        hits[0].url,
        "https://en.wikipedia.org/wiki/Rust_(programming_language)"
    );
    assert_eq!(
        hits[0].snippet,
        "Rust is a general-purpose programming language emphasizing performance & safety."
    );

    let open = r#"["rust",["Rust"],["Systems language"],["https://en.wikipedia.org/wiki/Rust"]]"#;
    let hits = parse_wikipedia_json(open, "en", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].url, "https://en.wikipedia.org/wiki/Rust");
}

#[test]
fn parses_brave_html_results() {
    let html = r#"
    <div data-type="web" class="snippet">
      <a href="https://example.org/rust-async"><span class="title">Rust Async Guide</span></a>
      <div class="snippet-description">Deep dive into futures &amp; executors.</div>
    </div>"#;
    let hits = parse_brave_html(html, 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Rust Async Guide");
    assert_eq!(hits[0].url, "https://example.org/rust-async");
    assert_eq!(hits[0].snippet, "Deep dive into futures & executors.");
}

// ---------------------------------------------------------------------------
// 2. URL canonicalization & tracking-link deduplication
// ---------------------------------------------------------------------------

#[test]
fn canonicalizes_urls_and_strips_tracking_parameters_ports_fragments_and_trailing_slashes() {
    assert_eq!(
        canonicalize_url("HTTPS://Example.COM:443/docs/rust/?utm_source=x&utm_medium=y&id=42&fbclid=abc#section"),
        Some("https://example.com/docs/rust?id=42".to_string())
    );
    assert_eq!(
        canonicalize_url("http://EXAMPLE.org:80/"),
        Some("http://example.org/".to_string())
    );
    assert_eq!(
        canonicalize_url("https://example.com/a/b///?gclid=1&yclid=2&ref=hn"),
        Some("https://example.com/a/b".to_string())
    );
    assert_eq!(
        canonicalize_url("https://example.com:8443/api/"),
        Some("https://example.com:8443/api".to_string())
    );
    assert_eq!(canonicalize_url("javascript:alert(1)"), None);
    assert_eq!(canonicalize_url("ftp://example.com/file"), None);
}

#[test]
fn tracking_variants_deduplicate_into_a_single_rrf_boosted_result() {
    let outputs = vec![
        EngineOutput {
            engine: "duckduckgo".into(),
            weight: 1.0,
            hits: vec![
                RawHit {
                    title: "Unique A".into(),
                    url: "https://alpha.example/page".into(),
                    snippet: "From DDG".into(),
                    rank: 1,
                },
                RawHit {
                    title: "Shared Page".into(),
                    url: "https://Shared.Example:443/post/?utm_source=ddg#top".into(),
                    snippet: "Short".into(),
                    rank: 2,
                },
            ],
        },
        EngineOutput {
            engine: "startpage".into(),
            weight: 1.1,
            hits: vec![
                RawHit {
                    title: "Unique B".into(),
                    url: "https://beta.example/page".into(),
                    snippet: "From Startpage".into(),
                    rank: 1,
                },
                RawHit {
                    title: "Shared Page".into(),
                    url: "https://shared.example/post?fbclid=xyz&ref=google".into(),
                    snippet: "Longer descriptive snippet from Startpage.".into(),
                    rank: 2,
                },
            ],
        },
    ];

    let ranked = fuse_and_rank(&outputs, 5, 2);
    assert_eq!(ranked.len(), 3);
    // Shared page appears in BOTH engines at rank 2, so RRF (1/62 + 1.1/62) beats single rank-1 (1.1/61).
    assert_eq!(ranked[0].url, "https://shared.example/post");
    assert_eq!(
        ranked[0].snippet,
        "Longer descriptive snippet from Startpage."
    );
    assert_eq!(ranked[0].engines, vec!["duckduckgo", "startpage"]);
    // Next is Startpage rank-1 (weight 1.1 / 61) ahead of DDG rank-1 (weight 1.0 / 61).
    assert_eq!(ranked[1].url, "https://beta.example/page");
    assert_eq!(ranked[2].url, "https://alpha.example/page");
}

#[test]
fn rrf_enforces_max_per_host_and_preserves_relevance_order() {
    let outputs = vec![EngineOutput {
        engine: "duckduckgo".into(),
        weight: 1.0,
        hits: vec![
            RawHit {
                title: "Docs 1".into(),
                url: "https://docs.rs/a".into(),
                snippet: "s1".into(),
                rank: 1,
            },
            RawHit {
                title: "Docs 2".into(),
                url: "https://www.docs.rs/b".into(),
                snippet: "s2".into(),
                rank: 2,
            },
            RawHit {
                title: "Docs 3".into(),
                url: "https://docs.rs/c".into(),
                snippet: "s3".into(),
                rank: 3,
            },
            RawHit {
                title: "Other".into(),
                url: "https://crates.io/tokio".into(),
                snippet: "s4".into(),
                rank: 4,
            },
        ],
    }];

    let capped = fuse_and_rank(&outputs, 5, 2);
    assert_eq!(capped.len(), 3);
    assert_eq!(capped[0].url, "https://docs.rs/a");
    assert_eq!(capped[1].url, "https://www.docs.rs/b");
    assert_eq!(capped[2].url, "https://crates.io/tokio");

    // max_per_host = 0 disables the per-host cap.
    let uncapped = fuse_and_rank(&outputs, 5, 0);
    assert_eq!(uncapped.len(), 4);
}

// ---------------------------------------------------------------------------
// 3. Transport: 202/403 fallback, transient retry, SSRF redirect check, proxy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn http_202_and_403_trigger_fallback_transport_with_firefox_headers() {
    for status in ["202 Accepted", "403 Forbidden"] {
        let (base, seen) = serve_sequence(vec![
            http_response(status, "text/html", &[], "challenge"),
            http_response("200 OK", "text/html", &[], "<p>ok</p>"),
        ])
        .await;

        let http = SearchHttp::for_test(true);
        let cancel = CancellationToken::new();
        let deadline = TokioInstant::now() + Duration::from_secs(5);
        let resp = http
            .get_text(
                reqwest::Url::parse(&format!("{base}/search")).unwrap(),
                AcceptKind::Html,
                None,
                deadline,
                &cancel,
            )
            .await
            .unwrap();

        assert_eq!(resp.body, "<p>ok</p>");
        assert_eq!(resp.transport, TransportKind::Fallback);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2, "{status}");
        assert!(reqs[0].to_ascii_lowercase().contains("chrome/"), "{}", reqs[0]);
        assert!(
            reqs[1].to_ascii_lowercase().contains("firefox/"),
            "{}",
            reqs[1]
        );
    }
}

#[tokio::test]
async fn duckduckgo_falls_back_to_lite_endpoint_when_html_returns_202() {
    let (html_base, html_seen) = serve_sequence(vec![
        http_response("202 Accepted", "text/html", &[], "anomaly"),
        http_response("202 Accepted", "text/html", &[], "anomaly"),
    ])
    .await;
    let (lite_base, lite_seen) = serve_sequence(vec![http_response(
        "200 OK",
        "text/html",
        &[],
        SAMPLE_DDG_LITE,
    )])
    .await;

    let engine = DuckDuckGoEngine::with_bases(
        format!("{html_base}/html/"),
        format!("{lite_base}/lite/"),
    );
    let http = SearchHttp::for_test(true);
    let cancel = CancellationToken::new();
    let deadline = TokioInstant::now() + Duration::from_secs(5);
    let query = SearchQuery::new("reqwest rust".into(), 5, None);

    let hits = engine.search(&http, &query, deadline, &cancel).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].url, "https://crates.io/crates/reqwest");
    assert_eq!(html_seen.lock().unwrap().len(), 2);
    assert_eq!(lite_seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn transient_503_retries_once_within_budget_and_succeeds() {
    let (base, seen) = serve_sequence(vec![
        http_response("503 Service Unavailable", "text/plain", &[], "busy"),
        http_response("200 OK", "text/html", &[], "recovered"),
    ])
    .await;

    let http = SearchHttp::for_test(true);
    let cancel = CancellationToken::new();
    let deadline = TokioInstant::now() + Duration::from_secs(5);
    let resp = http
        .get_text(
            reqwest::Url::parse(&format!("{base}/q")).unwrap(),
            AcceptKind::Html,
            None,
            deadline,
            &cancel,
        )
        .await
        .unwrap();

    assert_eq!(resp.body, "recovered");
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn transient_error_is_retried_at_most_once() {
    let (base, seen) = serve_sequence(vec![
        http_response("502 Bad Gateway", "text/plain", &[], "bad 1"),
        http_response("502 Bad Gateway", "text/plain", &[], "bad 2"),
        http_response("200 OK", "text/plain", &[], "should not reach"),
    ])
    .await;

    let http = SearchHttp::for_test(true);
    let cancel = CancellationToken::new();
    let deadline = TokioInstant::now() + Duration::from_secs(5);
    let err = http
        .get_text(
            reqwest::Url::parse(&format!("{base}/q")).unwrap(),
            AcceptKind::Html,
            None,
            deadline,
            &cancel,
        )
        .await
        .unwrap_err();

    assert!(matches!(err, EngineError::Http { status: 502, .. }), "{err:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn ssrf_blocks_private_and_loopback_targets_by_default() {
    let http = SearchHttp::for_test(false);
    let cancel = CancellationToken::new();
    let deadline = TokioInstant::now() + Duration::from_secs(5);

    for raw in [
        "http://127.0.0.1:8080/sp/search?query=test",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/internal",
        "http://localhost/search",
        "http://[::1]:8080/",
    ] {
        let err = http
            .get_text(
                reqwest::Url::parse(raw).unwrap(),
                AcceptKind::Html,
                None,
                deadline,
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::Ssrf(_)), "{raw}: {err:?}");
    }
}

#[tokio::test]
async fn ssrf_revalidates_every_manual_redirect_hop() {
    let (base, _seen) = serve_sequence(vec![http_response(
        "302 Found",
        "text/plain",
        &[("Location", "http://169.254.169.254/latest/meta-data/")],
        "",
    )])
    .await;

    let mut http = SearchHttp::for_test(false);
    http.allow_private_initial_only = true;
    let cancel = CancellationToken::new();
    let deadline = TokioInstant::now() + Duration::from_secs(5);

    let err = http
        .get_text(
            reqwest::Url::parse(&format!("{base}/start")).unwrap(),
            AcceptKind::Html,
            None,
            deadline,
            &cancel,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EngineError::Ssrf(_)), "{err:?}");
}

#[test]
fn proxy_env_reads_standard_proxy_variables_case_insensitively() {
    let env = ProxyEnv::from_lookup(|k| match k {
        "HTTPS_PROXY" => Some("http://proxy.local:8443".into()),
        "http_proxy" => Some("http://proxy.local:8080".into()),
        "ALL_PROXY" => Some("http://all.local:9000".into()),
        "NO_PROXY" => Some("localhost,127.0.0.1,.corp".into()),
        _ => None,
    });
    assert_eq!(env.https_proxy.as_deref(), Some("http://proxy.local:8443"));
    assert_eq!(env.http_proxy.as_deref(), Some("http://proxy.local:8080"));
    assert_eq!(env.all_proxy.as_deref(), Some("http://all.local:9000"));
    assert_eq!(env.no_proxy.as_deref(), Some("localhost,127.0.0.1,.corp"));
    // Building clients with those proxies must not panic.
    let _ = SearchHttp::from_proxy_env(&env);
}

// ---------------------------------------------------------------------------
// 4. Tiered sweep, Tier 1 -> Tier 2 fallback, early cancellation, timeout/cancel
// ---------------------------------------------------------------------------

struct MockEngine {
    id: &'static str,
    tier: u8,
    weight: f64,
    delay: Duration,
    calls: Arc<AtomicUsize>,
    result: Arc<dyn Fn() -> Result<Vec<RawHit>, EngineError> + Send + Sync>,
}

#[async_trait]
impl SearchEngine for MockEngine {
    fn id(&self) -> &'static str {
        self.id
    }

    fn tier(&self) -> u8 {
        self.tier
    }

    fn weight(&self) -> f64 {
        self.weight
    }

    async fn search(
        &self,
        _http: &SearchHttp,
        _query: &SearchQuery,
        deadline: TokioInstant,
        cancel: &CancellationToken,
    ) -> Result<Vec<RawHit>, EngineError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.delay.is_zero() {
            tokio::select! {
                _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                _ = tokio::time::sleep_until(deadline) => return Err(EngineError::Timeout),
                _ = tokio::time::sleep(self.delay) => {}
            }
        }
        (self.result)()
    }
}

#[tokio::test]
async fn tier1_failure_falls_back_to_tier2() {
    let t1_calls = Arc::new(AtomicUsize::new(0));
    let t2_calls = Arc::new(AtomicUsize::new(0));

    let engines: Vec<Arc<dyn SearchEngine>> = vec![
        Arc::new(MockEngine {
            id: "duckduckgo",
            tier: 1,
            weight: 1.0,
            delay: Duration::ZERO,
            calls: t1_calls.clone(),
            result: Arc::new(|| Err(EngineError::Challenge { status: 202 })),
        }),
        Arc::new(MockEngine {
            id: "startpage",
            tier: 1,
            weight: 1.1,
            delay: Duration::ZERO,
            calls: t1_calls.clone(),
            result: Arc::new(|| Ok(Vec::new())),
        }),
        Arc::new(MockEngine {
            id: "wikipedia",
            tier: 2,
            weight: 0.85,
            delay: Duration::ZERO,
            calls: t2_calls.clone(),
            result: Arc::new(|| {
                Ok(vec![RawHit {
                    title: "Rust (programming language)".into(),
                    url: "https://en.wikipedia.org/wiki/Rust".into(),
                    snippet: "Systems language.".into(),
                    rank: 1,
                }])
            }),
        }),
    ];

    let tool = WebSearch::with_custom(
        WebSearchSettings::default(),
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(50),
    );
    let dir = TempDir::new();
    let (ctx, mut events) = ctx_with_events(&dir);

    let out = tool
        .run(&ctx, json!({ "query": "Rust programming language" }))
        .await
        .unwrap();

    assert_eq!(t1_calls.load(Ordering::SeqCst), 2);
    assert_eq!(t2_calls.load(Ordering::SeqCst), 1);
    assert!(out.text.contains("1. Rust (programming language)"));
    assert!(out.text.contains("URL: https://en.wikipedia.org/wiki/Rust"));
    assert!(out.text.contains("Snippet: Systems language."));
    assert!(out.text.contains("WebFetch"));
    assert!(out.text.contains(net::UNTRUSTED));
    assert_eq!(out.meta.items, Some(1));

    let mut progress = String::new();
    while let Ok(ev) = events.try_recv() {
        if let AgentEvent::ToolCallProgress { chunk, .. } = ev {
            progress.push_str(&chunk);
        }
    }
    assert!(progress.contains("Searching web: \"Rust programming language\""), "{progress}");
    assert!(progress.contains("Found 1 sources (wikipedia)"), "{progress}");
}

#[tokio::test]
async fn fast_engine_triggers_early_cancellation_of_slow_sibling() {
    let fast_hits: Vec<RawHit> = (1..=5)
        .map(|i| RawHit {
            title: format!("Result {i}"),
            url: format!("https://site{i}.example/page"),
            snippet: format!("Snippet {i}"),
            rank: i,
        })
        .collect();

    let slow_cancelled = Arc::new(AtomicUsize::new(0));
    struct SlowEngine(Arc<AtomicUsize>);
    #[async_trait]
    impl SearchEngine for SlowEngine {
        fn id(&self) -> &'static str {
            "startpage"
        }
        fn tier(&self) -> u8 {
            1
        }
        async fn search(
            &self,
            _http: &SearchHttp,
            _query: &SearchQuery,
            _deadline: TokioInstant,
            cancel: &CancellationToken,
        ) -> Result<Vec<RawHit>, EngineError> {
            struct CancelGuard(CancellationToken, Arc<AtomicUsize>);
            impl Drop for CancelGuard {
                fn drop(&mut self) {
                    if self.0.is_cancelled() {
                        self.1.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            let _guard = CancelGuard(cancel.clone(), self.0.clone());
            tokio::select! {
                _ = cancel.cancelled() => Err(EngineError::Cancelled),
                _ = tokio::time::sleep(Duration::from_secs(10)) => Ok(Vec::new()),
            }
        }
    }

    let engines: Vec<Arc<dyn SearchEngine>> = vec![
        Arc::new(MockEngine {
            id: "duckduckgo",
            tier: 1,
            weight: 1.0,
            delay: Duration::from_millis(5),
            calls: Arc::new(AtomicUsize::new(0)),
            result: Arc::new(move || Ok(fast_hits.clone())),
        }),
        Arc::new(SlowEngine(slow_cancelled.clone())),
    ];

    let tool = WebSearch::with_custom(
        WebSearchSettings {
            timeout_secs: 10,
            ..WebSearchSettings::default()
        },
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(40),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);

    let start = Instant::now();
    let out = tool
        .run(&ctx, json!({ "query": "rust", "max_results": 5 }))
        .await
        .unwrap();
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "slow engine should have been cancelled early, took {elapsed:?}"
    );
    assert_eq!(out.meta.items, Some(5));
    // Give spawned task a tick to observe cancellation.
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(slow_cancelled.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn timeout_names_engines_and_does_not_retry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let engines: Vec<Arc<dyn SearchEngine>> = vec![Arc::new(MockEngine {
        id: "duckduckgo",
        tier: 1,
        weight: 1.0,
        delay: Duration::from_secs(5),
        calls: calls.clone(),
        result: Arc::new(|| Ok(Vec::new())),
    })];

    let tool = WebSearch::with_custom(
        WebSearchSettings {
            timeout_secs: 1,
            ..WebSearchSettings::default()
        },
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(20),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);

    let err = tool.run(&ctx, json!({ "query": "slow" })).await.unwrap_err();
    assert!(err.to_string().contains("timed out"), "{err}");
    assert!(err.to_string().contains("duckduckgo"), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancellation_stops_search_promptly() {
    let engines: Vec<Arc<dyn SearchEngine>> = vec![Arc::new(MockEngine {
        id: "duckduckgo",
        tier: 1,
        weight: 1.0,
        delay: Duration::from_secs(10),
        calls: Arc::new(AtomicUsize::new(0)),
        result: Arc::new(|| Ok(Vec::new())),
    })];

    let tool = WebSearch::with_custom(
        WebSearchSettings::default(),
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(20),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);
    let cancel = ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel.cancel();
    });

    let err = tool
        .run(&ctx, json!({ "query": "cancelled query" }))
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Cancelled), "{err:?}");
}

// ---------------------------------------------------------------------------
// 5. Per-turn query deduplication, truncation, empty query, schema, permissions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn duplicate_normalized_queries_in_one_turn_return_cached_results_without_hitting_network() {
    let calls = Arc::new(AtomicUsize::new(0));
    let engines: Vec<Arc<dyn SearchEngine>> = vec![Arc::new(MockEngine {
        id: "duckduckgo",
        tier: 1,
        weight: 1.0,
        delay: Duration::ZERO,
        calls: calls.clone(),
        result: Arc::new(|| {
            Ok(vec![RawHit {
                title: "Rust Async".into(),
                url: "https://rust-lang.org/async".into(),
                snippet: "Async book.".into(),
                rank: 1,
            }])
        }),
    })];

    let tool = WebSearch::with_custom(
        WebSearchSettings::default(),
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(20),
    );
    let dir = TempDir::new();
    let (mut ctx, _ws) = ctx_for(&dir);
    ctx.search_cache = Some(Arc::new(TurnSearchCache::default()));

    let first = tool
        .run(&ctx, json!({ "query": "  Rust   Async " }))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!first.text.contains("[Cached search result]"));

    let second = tool
        .run(&ctx, json!({ "query": "rust async" }))
        .await
        .unwrap();
    // Network engine must NOT be called a second time.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(second.text.contains("[Cached search result]"), "{}", second.text);
    assert!(second.text.contains("https://rust-lang.org/async"), "{}", second.text);
    assert_eq!(normalize_query("  Rust   Async "), "rust async");
}

#[tokio::test]
async fn end_to_end_local_mock_servers_fuse_ddg_and_startpage_without_keys() {
    let (ddg_base, _) = serve_sequence(vec![http_response(
        "200 OK",
        "text/html; charset=utf-8",
        &[],
        SAMPLE_DDG_HTML,
    )])
    .await;
    let (sp_base, _) = serve_sequence(vec![http_response(
        "200 OK",
        "text/html; charset=utf-8",
        &[],
        SAMPLE_STARTPAGE_HTML,
    )])
    .await;
    let (wiki_base, _) = serve_sequence(vec![http_response(
        "200 OK",
        "application/json",
        &[],
        SAMPLE_WIKIPEDIA_JSON,
    )])
    .await;

    let engines: Vec<Arc<dyn SearchEngine>> = vec![
        Arc::new(DuckDuckGoEngine::with_bases(
            format!("{ddg_base}/html/"),
            format!("{ddg_base}/lite/"),
        )),
        Arc::new(StartpageEngine::with_base(format!("{sp_base}/sp/search"))),
        Arc::new(WikipediaEngine::with_api(format!("{wiki_base}/api.php"))),
    ];

    let tool = WebSearch::with_custom(
        WebSearchSettings::default(),
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(500),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);

    let out = tool
        .run(&ctx, json!({ "query": "rust tokio", "max_results": 5 }))
        .await
        .unwrap();

    // `https://tokio.rs/tokio/tutorial` was returned by BOTH DDG (`?utm_source=ddg#intro`)
    // and Startpage (`?fbclid=12345`), so it canonicalizes and ranks #1 via RRF.
    assert!(
        out.text.contains("1. Tokio"),
        "expected fused Tokio hit at rank 1:\n{}",
        out.text
    );
    assert!(out.text.contains("URL: https://tokio.rs/tokio/tutorial\n"));
    assert!(out.text.contains("URL: https://doc.rust-lang.org/book\n"));
    assert!(out.text.contains("URL: https://docs.rs/tokio/latest/tokio\n"));
    assert_eq!(out.meta.items, Some(3));
}

#[tokio::test]
async fn empty_query_and_empty_results_produce_clear_messages() {
    let engines: Vec<Arc<dyn SearchEngine>> = vec![Arc::new(MockEngine {
        id: "duckduckgo",
        tier: 1,
        weight: 1.0,
        delay: Duration::ZERO,
        calls: Arc::new(AtomicUsize::new(0)),
        result: Arc::new(|| Ok(Vec::new())),
    })];
    let tool = WebSearch::with_custom(
        WebSearchSettings::default(),
        engines,
        SearchHttp::for_test(true),
        Duration::from_millis(20),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);

    for bad in [json!({}), json!({ "query": "   " })] {
        let err = tool.run(&ctx, bad).await.unwrap_err();
        assert_eq!(err.to_string(), "No query provided.");
    }

    let out = tool
        .run(&ctx, json!({ "query": "zzzz-nothing-found" }))
        .await
        .unwrap();
    assert!(out.text.contains("No results found."), "{}", out.text);
    assert_eq!(out.meta.items, Some(0));
}

#[tokio::test]
async fn long_search_output_truncates_with_explicit_total_char_marker() {
    let hits: Vec<RawHit> = (1..=10)
        .map(|i| RawHit {
            title: format!("Result title number {i}"),
            url: format!("https://host{i}.example/article"),
            snippet: "Detailed summary text about Rust networking and search. ".repeat(6),
            rank: i,
        })
        .collect();

    let tool = WebSearch::with_custom(
        WebSearchSettings {
            max_output_chars: 500,
            ..WebSearchSettings::default()
        },
        vec![Arc::new(MockEngine {
            id: "duckduckgo",
            tier: 1,
            weight: 1.0,
            delay: Duration::ZERO,
            calls: Arc::new(AtomicUsize::new(0)),
            result: Arc::new(move || Ok(hits.clone())),
        })],
        SearchHttp::for_test(true),
        Duration::from_millis(20),
    );
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);

    let out = tool
        .run(&ctx, json!({ "query": "rust", "max_results": 10 }))
        .await
        .unwrap();
    assert!(out.meta.truncated);
    assert!(out.text.contains("(truncated, "), "{}", out.text);
    assert!(out.text.contains(" chars total)"), "{}", out.text);
}

#[test]
fn permission_offers_tool_scope_and_skips_empty_queries() {
    let dir = TempDir::new();
    let ws = Workspace::open(dir.path()).unwrap();
    let tool = WebSearch::default();

    let need = tool
        .permission(&ws, &json!({ "query": "rust async channels" }))
        .unwrap();
    assert_eq!(need.kind, PermissionKind::FetchUrl);
    assert_eq!(need.detail, "rust async channels");
    assert_eq!(
        need.scopes(dir.path()),
        vec![ScopeKey::Tool {
            name: "WebSearch".into()
        }]
    );

    assert!(tool.permission(&ws, &json!({})).is_none());
    assert!(tool.permission(&ws, &json!({ "query": "  " })).is_none());
    assert!(tool.concurrent());
}

/// Live network smoke test verifying real keyless search against public engines.
/// Run manually with: `cargo test -p yaca-core live_keyless_web_search_smoke -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_keyless_web_search_smoke() {
    let dir = TempDir::new();
    let (ctx, _ws) = ctx_for(&dir);
    let out = WebSearch::default()
        .run(&ctx, json!({ "query": "Rust programming language official site", "max_results": 5 }))
        .await
        .expect("live keyless web search should return results");
    assert!(out.meta.items.unwrap_or(0) > 0, "no results:\n{}", out.text);
    assert!(out.text.contains("URL: https://"), "{}", out.text);
}
