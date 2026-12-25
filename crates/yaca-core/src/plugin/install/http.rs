//! Bounded synchronous HTTP GET helper built on the workspace's async `reqwest`.
//!
//! Installer operations run synchronously (in CLI commands or Tauri
//! `spawn_blocking` tasks). Running the request on a short-lived dedicated
//! thread with a current-thread Tokio runtime avoids runtime-nesting panics
//! whether the caller is a sync test, a `spawn_blocking` worker, or `#[tokio::main]`.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, ClientBuilder, Url};

use crate::tool::net::{is_blocked_hostname, is_blocked_ip};

const TIMEOUT: Duration = Duration::from_secs(20);
const USER_AGENT: &str = "Yaca";
const MAX_REDIRECTS: usize = 5;

fn is_loopback_host(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let bare = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn validate_parsed_url(url: &Url, raw: &str) -> Result<(), String> {
    let Some(host) = url.host_str() else {
        return Err(format!("URL «{raw}» has no host"));
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL must not contain credentials".into());
    }
    let loopback = is_loopback_host(url);
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        "http" => return Err("only https URLs are allowed (http is permitted only for localhost)".into()),
        other => return Err(format!("unsupported URL scheme «{other}»")),
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        if !ip.is_loopback() && is_blocked_ip(ip) {
            return Err(format!("blocked private or local network address: {ip}"));
        }
        return Ok(());
    }
    if !loopback && is_blocked_hostname(bare) {
        return Err(format!("blocked private or local network host: {bare}"));
    }
    Ok(())
}

/// Validates that `url` is an HTTPS URL or a loopback HTTP URL (for local tests
/// and dev servers) with no embedded credentials or private/link-local target.
pub fn check_http_url(url: &str) -> Result<(), String> {
    let parsed = Url::parse(url).map_err(|_| format!("invalid URL «{url}»"))?;
    validate_parsed_url(&parsed, url)
}

/// Checks whether two valid HTTP(S) URLs share scheme, host, and effective port.
pub fn check_same_origin(base: &str, candidate: &str) -> Result<(), String> {
    let a = Url::parse(base).map_err(|_| format!("invalid URL «{base}»"))?;
    let b = Url::parse(candidate).map_err(|_| format!("invalid URL «{candidate}»"))?;
    if a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
    {
        Ok(())
    } else {
        Err(format!(
            "cross-origin URL «{candidate}» does not match «{base}»"
        ))
    }
}

#[derive(Debug)]
struct InstallerResolver;

impl Resolve for InstallerResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let host = name.as_str().trim_start_matches('[').trim_end_matches(']');
            let bare = host.trim_end_matches('.');
            let loopback_name = bare.eq_ignore_ascii_case("localhost");
            if !loopback_name && is_blocked_hostname(bare) {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("blocked private or local network host: {bare}"),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            if let Ok(ip) = bare.parse::<IpAddr>() {
                if !ip.is_loopback() && is_blocked_ip(ip) {
                    return Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!("blocked private or local network address: {ip}"),
                    )) as Box<dyn std::error::Error + Send + Sync>);
                }
                let addrs: Addrs = Box::new(std::iter::once(SocketAddr::new(ip, 0)));
                return Ok(addrs);
            }
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((bare, 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            let filtered: Vec<SocketAddr> = resolved
                .into_iter()
                .filter(|addr| {
                    let ip = addr.ip();
                    if loopback_name {
                        ip.is_loopback()
                    } else {
                        !is_blocked_ip(ip)
                    }
                })
                .collect();
            if filtered.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("blocked private or local network address for {bare}"),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            let addrs: Addrs = Box::new(filtered.into_iter());
            Ok(addrs)
        })
    }
}

/// Fetches `url` up to `max_bytes`, returning the response body or an error.
pub fn get_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut current = Url::parse(url).map_err(|_| format!("invalid URL «{url}»"))?;
    validate_parsed_url(&current, url)?;
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("cannot start HTTP runtime: {e}"))?;
        rt.block_on(async move {
            let client = ClientBuilder::new()
                .redirect(reqwest::redirect::Policy::none())
                .dns_resolver(std::sync::Arc::new(InstallerResolver))
                .timeout(TIMEOUT)
                .user_agent(USER_AGENT)
                .build()
                .map_err(|e| format!("HTTP client error: {e}"))?;
            let resp = fetch_with_redirects(&client, &mut current).await?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {} from {current}", resp.status()));
            }
            if let Some(len) = resp.content_length() {
                if usize::try_from(len).unwrap_or(usize::MAX) > max_bytes {
                    return Err(format!("response from {current} exceeds {max_bytes} bytes"));
                }
            }
            read_capped(resp, &current, max_bytes).await
        })
    })
    .join()
    .map_err(|_| "HTTP worker thread panicked".to_string())?
}

async fn fetch_with_redirects(client: &Client, current: &mut Url) -> Result<reqwest::Response, String> {
    for _ in 0..=MAX_REDIRECTS {
        validate_parsed_url(current, current.as_str())?;
        let resp = client
            .get(current.clone())
            .send()
            .await
            .map_err(|e| format!("request to {current} failed: {e}"))?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("redirect from {current} missing Location header"))?;
            let next = current
                .join(location)
                .map_err(|_| format!("invalid redirect target «{location}» from {current}"))?;
            validate_parsed_url(&next, next.as_str())?;
            *current = next;
            continue;
        }
        return Ok(resp);
    }
    Err(format!("too many redirects fetching {current}"))
}

async fn read_capped(
    resp: reqwest::Response,
    url: &Url,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let mut stream = resp.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("reading response from {url} failed: {e}"))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("response from {url} exceeds {max_bytes} bytes"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Fetches `url` as UTF-8 text up to `max_bytes`.
pub fn get_text(url: &str, max_bytes: usize) -> Result<String, String> {
    let bytes = get_bytes(url, max_bytes)?;
    String::from_utf8(bytes).map_err(|_| format!("response from {url} is not valid UTF-8"))
}
