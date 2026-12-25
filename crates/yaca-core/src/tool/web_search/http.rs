//! Resilient HTTP transport for keyless local `WebSearch`.
//!
//! Two distinct `reqwest::Client` pools:
//! - `primary`: HTTP/2 + HTTP/1.1 with realistic Chromium desktop headers.
//! - `fallback`: HTTP/1.1-only with a Firefox desktop header profile, activated
//!   automatically on HTTP `202` (DuckDuckGo rate-limit/challenge) or `403`.
//!
//! Redirects are followed manually (never by `reqwest`) so every hop is checked
//! against [`crate::tool::net::check_ssrf`]. Transient network/5xx errors retry
//! at most once with a short backoff when remaining budget allows; timeouts,
//! cancellations, and SSRF rejections are never retried.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, CACHE_CONTROL, LOCATION, REFERER, USER_AGENT,
};
use reqwest::{Client, ClientBuilder, Proxy, StatusCode, Url};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::tool::net;

use super::engines::EngineError;

const MAX_REDIRECTS: usize = 5;
const MAX_SEARCH_BODY_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_RETRY_BACKOFF: Duration = Duration::from_millis(250);
const MIN_RETRY_ROOM: Duration = Duration::from_millis(400);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

const PRIMARY_USER_AGENTS: &[&str] = &[
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36 Edg/134.0.0.0",
];

const FALLBACK_USER_AGENTS: &[&str] = &[
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:136.0) Gecko/20100101 Firefox/136.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:136.0) Gecko/20100101 Firefox/136.0",
    "Mozilla/5.0 (X11; Linux x86_64; rv:135.0) Gecko/20100101 Firefox/135.0",
];

static UA_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcceptKind {
    Html,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportKind {
    Primary,
    Fallback,
}

#[derive(Debug, Clone)]
pub(crate) struct HttpBody {
    pub status: u16,
    pub body: String,
    #[cfg(test)]
    pub transport: TransportKind,
}

/// Parsed proxy environment variables (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProxyEnv {
    pub https_proxy: Option<String>,
    pub http_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub no_proxy: Option<String>,
}

impl ProxyEnv {
    pub(crate) fn from_system() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub(crate) fn from_lookup<F>(mut get: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        let read = |upper: &str, lower: &str, f: &mut F| -> Option<String> {
            f(upper)
                .or_else(|| f(lower))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        ProxyEnv {
            https_proxy: read("HTTPS_PROXY", "https_proxy", &mut get),
            http_proxy: read("HTTP_PROXY", "http_proxy", &mut get),
            all_proxy: read("ALL_PROXY", "all_proxy", &mut get),
            no_proxy: read("NO_PROXY", "no_proxy", &mut get),
        }
    }
}

/// Shared primary + fallback HTTP transport for `WebSearch`.
#[derive(Clone)]
pub(crate) struct SearchHttp {
    primary: Client,
    fallback: Client,
    retry_backoff: Duration,
    #[cfg(test)]
    pub(crate) allow_private_net: bool,
    #[cfg(test)]
    pub(crate) allow_private_initial_only: bool,
}

impl Default for SearchHttp {
    fn default() -> Self {
        Self::from_proxy_env(&ProxyEnv::from_system())
    }
}

impl SearchHttp {
    pub(crate) fn from_proxy_env(env: &ProxyEnv) -> Self {
        let primary = build_client(env, false);
        let fallback = build_client(env, true);
        SearchHttp {
            primary,
            fallback,
            retry_backoff: DEFAULT_RETRY_BACKOFF,
            #[cfg(test)]
            allow_private_net: false,
            #[cfg(test)]
            allow_private_initial_only: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(allow_private_net: bool) -> Self {
        let mut http = Self::from_proxy_env(&ProxyEnv::default());
        http.retry_backoff = Duration::from_millis(10);
        http.allow_private_net = allow_private_net;
        http
    }

    /// Executes a GET request using `primary` first, switching to `fallback` on
    /// HTTP `202`/`403`, and retrying transient network/5xx errors at most once
    /// if time remains in `deadline`.
    pub(crate) async fn get_text(
        &self,
        url: Url,
        accept: AcceptKind,
        lang_hint: Option<&str>,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<HttpBody, EngineError> {
        self.get_with_transport(
            url,
            accept,
            lang_hint,
            TransportKind::Primary,
            true,
            deadline,
            cancel,
        )
        .await
    }

    /// Executes a GET request directly on the fallback HTTP/1.1 transport (used
    /// by engine-level fallbacks like DuckDuckGo Lite after HTML challenge).
    pub(crate) async fn get_text_fallback(
        &self,
        url: Url,
        accept: AcceptKind,
        lang_hint: Option<&str>,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<HttpBody, EngineError> {
        self.get_with_transport(
            url,
            accept,
            lang_hint,
            TransportKind::Fallback,
            false,
            deadline,
            cancel,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn get_with_transport(
        &self,
        url: Url,
        accept: AcceptKind,
        lang_hint: Option<&str>,
        initial_transport: TransportKind,
        allow_challenge_fallback: bool,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<HttpBody, EngineError> {
        let mut transport = initial_transport;
        let mut switched_for_challenge = !allow_challenge_fallback;
        let mut retried_transient = false;

        loop {
            match self
                .fetch_once(&url, accept, lang_hint, transport, deadline, cancel)
                .await
            {
                Ok(resp) => return Ok(resp),
                Err(EngineError::Challenge { status }) if !switched_for_challenge => {
                    switched_for_challenge = true;
                    transport = TransportKind::Fallback;
                    if !has_budget(deadline, Duration::from_millis(50)) {
                        return Err(EngineError::Challenge { status });
                    }
                }
                Err(err) if is_transient(&err) && !retried_transient => {
                    retried_transient = true;
                    if !has_budget(deadline, self.retry_backoff + MIN_RETRY_ROOM) {
                        return Err(err);
                    }
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                        _ = tokio::time::sleep(self.retry_backoff) => {}
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// Sends a JSON POST request without following redirects (used for optional
    /// authenticated providers like Tavily so bearer tokens never leave their host).
    pub(crate) async fn post_json(
        &self,
        url: Url,
        bearer: &str,
        payload: &serde_json::Value,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<HttpBody, EngineError> {
        self.check_ssrf(&url).await?;
        let remaining = remaining_budget(deadline, cancel)?;
        let req = self
            .primary
            .post(url.clone())
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {bearer}"))
            .header(ACCEPT, "application/json")
            .json(payload)
            .timeout(remaining);

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(EngineError::Cancelled),
            res = req.send() => map_send_err(res)?,
        };

        let status = response.status();
        let bytes = read_bounded_body(response, deadline, cancel).await?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if status.is_redirection() {
            return Err(EngineError::Http {
                status: status.as_u16(),
                message: "redirect refused on authenticated request".into(),
            });
        }
        if !status.is_success() {
            return Err(EngineError::Http {
                status: status.as_u16(),
                message: body.chars().take(300).collect(),
            });
        }
        Ok(HttpBody {
            status: status.as_u16(),
            body,
            #[cfg(test)]
            transport: TransportKind::Primary,
        })
    }

    async fn fetch_once(
        &self,
        start: &Url,
        accept: AcceptKind,
        lang_hint: Option<&str>,
        transport: TransportKind,
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<HttpBody, EngineError> {
        let client = match transport {
            TransportKind::Primary => &self.primary,
            TransportKind::Fallback => &self.fallback,
        };
        let mut current = start.clone();

        for hop in 0..=MAX_REDIRECTS {
            if cancel.is_cancelled() {
                return Err(EngineError::Cancelled);
            }
            self.check_ssrf_hop(&current, hop).await?;
            let remaining = remaining_budget(deadline, cancel)?;
            let headers = browser_headers(transport, accept, lang_hint, &current);

            let req = client
                .get(current.clone())
                .headers(headers)
                .timeout(remaining);

            let response = tokio::select! {
                _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                res = req.send() => map_send_err(res)?,
            };

            let status = response.status();
            if status.is_redirection() {
                let next = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|loc| current.join(loc).ok())
                    .ok_or_else(|| EngineError::Http {
                        status: status.as_u16(),
                        message: "redirect without valid Location header".into(),
                    })?;
                // Re-validate every redirect hop before touching the next host.
                self.check_ssrf_hop(&next, hop + 1).await?;
                current = next;
                continue;
            }

            if status == StatusCode::ACCEPTED || status == StatusCode::FORBIDDEN {
                return Err(EngineError::Challenge {
                    status: status.as_u16(),
                });
            }

            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();

            let bytes = read_bounded_body(response, deadline, cancel).await?;
            let body = decode_body(&bytes, &content_type);

            if !status.is_success() {
                return Err(EngineError::Http {
                    status: status.as_u16(),
                    message: body.chars().take(240).collect(),
                });
            }

            return Ok(HttpBody {
                status: status.as_u16(),
                body,
                #[cfg(test)]
                transport,
            });
        }

        Err(EngineError::Network(format!(
            "more than {MAX_REDIRECTS} consecutive redirects"
        )))
    }

    async fn check_ssrf_hop(&self, url: &Url, hop: usize) -> Result<(), EngineError> {
        #[cfg(test)]
        if self.allow_private_net || (self.allow_private_initial_only && hop == 0) {
            return Ok(());
        }
        #[cfg(not(test))]
        let _ = hop;
        net::check_ssrf(url)
            .await
            .map_err(|e| EngineError::Ssrf(e.to_string()))
    }

    async fn check_ssrf(&self, url: &Url) -> Result<(), EngineError> {
        self.check_ssrf_hop(url, 0).await
    }
}

fn build_client(env: &ProxyEnv, http1_only: bool) -> Client {
    let mut builder = ClientBuilder::new()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT);

    if http1_only {
        builder = builder.http1_only();
    }

    builder = apply_proxies(builder, env);

    builder
        .build()
        .expect("search HTTP client is built from validated settings")
}

fn apply_proxies(mut builder: ClientBuilder, env: &ProxyEnv) -> ClientBuilder {
    let no_proxy = env
        .no_proxy
        .as_deref()
        .and_then(reqwest::NoProxy::from_string);

    let has_explicit =
        env.https_proxy.is_some() || env.http_proxy.is_some() || env.all_proxy.is_some();
    if !has_explicit {
        return builder;
    }

    // Clear reqwest's implicit env-proxy reader first when attaching explicit
    // proxies so NO_PROXY applies uniformly to every rule we add.
    builder = builder.no_proxy();

    if let Some(raw) = &env.https_proxy {
        match Proxy::https(raw) {
            Ok(proxy) => builder = builder.proxy(proxy.no_proxy(no_proxy.clone())),
            Err(err) => tracing::warn!(proxy = %raw, "ignoring invalid HTTPS_PROXY: {err}"),
        }
    }
    if let Some(raw) = &env.http_proxy {
        match Proxy::http(raw) {
            Ok(proxy) => builder = builder.proxy(proxy.no_proxy(no_proxy.clone())),
            Err(err) => tracing::warn!(proxy = %raw, "ignoring invalid HTTP_PROXY: {err}"),
        }
    }
    if let Some(raw) = &env.all_proxy {
        match Proxy::all(raw) {
            Ok(proxy) => builder = builder.proxy(proxy.no_proxy(no_proxy)),
            Err(err) => tracing::warn!(proxy = %raw, "ignoring invalid ALL_PROXY: {err}"),
        }
    }
    builder
}

fn browser_headers(
    transport: TransportKind,
    accept: AcceptKind,
    lang_hint: Option<&str>,
    url: &Url,
) -> HeaderMap {
    let idx = UA_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut headers = HeaderMap::new();

    let ua = match transport {
        TransportKind::Primary => PRIMARY_USER_AGENTS[idx % PRIMARY_USER_AGENTS.len()],
        TransportKind::Fallback => FALLBACK_USER_AGENTS[idx % FALLBACK_USER_AGENTS.len()],
    };
    headers.insert(USER_AGENT, HeaderValue::from_static(ua));

    let accept_value = match accept {
        AcceptKind::Html => {
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"
        }
        AcceptKind::Json => "application/json,text/plain;q=0.9,*/*;q=0.8",
    };
    headers.insert(ACCEPT, HeaderValue::from_static(accept_value));

    let lang = match lang_hint {
        Some("ru") => "ru-RU,ru;q=0.9,en-US;q=0.8,en;q=0.7",
        _ => "en-US,en;q=0.9",
    };
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static(lang));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("max-age=0"));

    match transport {
        TransportKind::Primary => {
            headers.insert("upgrade-insecure-requests", HeaderValue::from_static("1"));
            headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
            headers.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
            headers.insert("sec-fetch-site", HeaderValue::from_static("none"));
            headers.insert("sec-fetch-user", HeaderValue::from_static("?1"));
            headers.insert(
                "sec-ch-ua",
                HeaderValue::from_static(
                    "\"Chromium\";v=\"134\", \"Not:A-Brand\";v=\"24\", \"Google Chrome\";v=\"134\"",
                ),
            );
            headers.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
            headers.insert("sec-ch-ua-platform", HeaderValue::from_static("\"Windows\""));
        }
        TransportKind::Fallback => {
            headers.insert("upgrade-insecure-requests", HeaderValue::from_static("1"));
            headers.insert("dnt", HeaderValue::from_static("1"));
            let origin = url.origin().ascii_serialization();
            if origin != "null" {
                if let Ok(val) = HeaderValue::from_str(&format!("{origin}/")) {
                    headers.insert(REFERER, val);
                }
            }
        }
    }

    headers
}

fn has_budget(deadline: Instant, needed: Duration) -> bool {
    deadline.saturating_duration_since(Instant::now()) > needed
}

fn remaining_budget(
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<Duration, EngineError> {
    if cancel.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let now = Instant::now();
    if now >= deadline {
        return Err(EngineError::Timeout);
    }
    Ok(deadline.saturating_duration_since(now))
}

fn map_send_err(res: Result<reqwest::Response, reqwest::Error>) -> Result<reqwest::Response, EngineError> {
    res.map_err(|e| {
        if e.is_timeout() {
            EngineError::Timeout
        } else {
            EngineError::Network(e.to_string())
        }
    })
}

fn is_transient(err: &EngineError) -> bool {
    match err {
        EngineError::Network(_) => true,
        EngineError::Http { status, .. } => matches!(*status, 429 | 500 | 502 | 503 | 504),
        EngineError::Timeout
        | EngineError::Cancelled
        | EngineError::Challenge { .. }
        | EngineError::Parse(_)
        | EngineError::Ssrf(_)
        | EngineError::NotConfigured(_) => false,
    }
}

async fn read_bounded_body(
    response: reqwest::Response,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, EngineError> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    loop {
        let remaining = remaining_budget(deadline, cancel)?;
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err(EngineError::Cancelled),
            _ = tokio::time::sleep(remaining) => return Err(EngineError::Timeout),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = next else { break };
        let chunk = chunk.map_err(|e| {
            if e.is_timeout() {
                EngineError::Timeout
            } else {
                EngineError::Network(format!("stream interrupted: {e}"))
            }
        })?;
        let space = MAX_SEARCH_BODY_BYTES.saturating_sub(body.len());
        if space == 0 {
            break;
        }
        let take = chunk.len().min(space);
        body.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            break;
        }
    }
    Ok(body)
}

fn decode_body(bytes: &[u8], content_type: &str) -> String {
    let label = content_type
        .split(';')
        .skip(1)
        .filter_map(|param| param.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, value)| value.trim().trim_matches('"'));

    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);

    encoding.decode(bytes).0.into_owned()
}
