//! Lightweight loopback HTTP/CONNECT egress proxy for child processes spawned
//! during Yaca Verify.
//!
//! Blocks all non-loopback outbound traffic with `403 Forbidden` and emits
//! [`VerifyStreamEvent::EgressBlocked`] unless the request is a read-only
//! `GET`/`HEAD` to a host listed in the user-level `egress_allowlist`.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use super::security::{extract_host, is_loopback_host};
use super::types::VerifyStreamEvent;

pub type EgressSink = Arc<dyn Fn(VerifyStreamEvent) + Send + Sync>;

/// Running local HTTP/CONNECT proxy bound to `127.0.0.1:<port>`.
pub struct LoopbackEgressProxy {
    port: u16,
    stop: CancellationToken,
    blocked_hosts: Arc<Mutex<Vec<String>>>,
}

impl LoopbackEgressProxy {
    pub async fn start(
        allowlist: Vec<String>,
        on_event: EgressSink,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let stop = CancellationToken::new();
        let blocked_hosts = Arc::new(Mutex::new(Vec::<String>::new()));
        let allowlist: Arc<Vec<String>> = Arc::new(
            allowlist
                .into_iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect(),
        );

        let task_stop = stop.clone();
        let task_blocked = blocked_hosts.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = task_stop.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let allow = allowlist.clone();
                        let blocked = task_blocked.clone();
                        let sink = on_event.clone();
                        tokio::spawn(async move {
                            let _ = handle_client(stream, allow, blocked, sink).await;
                        });
                    }
                }
            }
        });

        Ok(LoopbackEgressProxy {
            port,
            stop,
            blocked_hosts,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Proxy environment variables injected into the child process.
    pub fn env_vars(&self) -> Vec<(String, String)> {
        let url = self.proxy_url();
        let no_proxy = "localhost,127.0.0.1,::1".to_string();
        vec![
            ("HTTP_PROXY".into(), url.clone()),
            ("HTTPS_PROXY".into(), url.clone()),
            ("ALL_PROXY".into(), url.clone()),
            ("http_proxy".into(), url.clone()),
            ("https_proxy".into(), url.clone()),
            ("all_proxy".into(), url),
            ("NO_PROXY".into(), no_proxy.clone()),
            ("no_proxy".into(), no_proxy),
        ]
    }

    pub fn blocked_hosts(&self) -> Vec<String> {
        self.blocked_hosts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn stop(&self) {
        self.stop.cancel();
    }
}

impl Drop for LoopbackEgressProxy {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn record_blocked(
    host: &str,
    blocked: &Mutex<Vec<String>>,
    on_event: &EgressSink,
) {
    {
        let mut guard = blocked.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.iter().any(|h| h == host) {
            guard.push(host.to_string());
        }
    }
    let ts_ms = now_ms();
    on_event(VerifyStreamEvent::EgressBlocked {
        host: host.to_string(),
        source: "process".into(),
        ts_ms,
    });
    on_event(VerifyStreamEvent::ProcessLog {
        stream: "stderr".into(),
        line: format!("[BLOCKED EGRESS: {host}]"),
        is_error: false,
        ts_ms,
    });
}

fn is_allowlisted(host: &str, allowlist: &[String]) -> bool {
    let lower = host.to_ascii_lowercase();
    allowlist.iter().any(|allowed| {
        if let Some(suffix) = allowed.strip_prefix("*.") {
            lower == suffix || lower.ends_with(&format!(".{suffix}"))
        } else {
            lower == *allowed
        }
    })
}

async fn handle_client(
    mut client: TcpStream,
    allowlist: Arc<Vec<String>>,
    blocked: Arc<Mutex<Vec<String>>>,
    on_event: EgressSink,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return write_forbidden(&mut client, "invalid-request").await;
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let rest = &buf[header_end + 4..];
    let mut lines = head.split("\r\n");
    let Some(req_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = req_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return write_forbidden(&mut client, "invalid-request").await;
    };

    if method.eq_ignore_ascii_case("CONNECT") {
        let host = extract_host(target);
        if is_loopback_host(&host) {
            let port: u16 = target
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse().ok())
                .unwrap_or(443);
            let mut upstream = TcpStream::connect((host.as_str(), port)).await?;
            client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await?;
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            return Ok(());
        }
        record_blocked(&host, &blocked, &on_event);
        return write_forbidden(&mut client, &host).await;
    }

    // Plain HTTP request through proxy (absolute URI or Host header).
    let (scheme, host, port, path) = parse_proxy_target(target, &head);
    let read_only = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    let allowed = is_loopback_host(&host) || (read_only && is_allowlisted(&host, &allowlist));
    if !allowed || scheme != "http" {
        let display_host = if host.is_empty() { target.to_string() } else { host };
        record_blocked(&display_host, &blocked, &on_event);
        return write_forbidden(&mut client, &display_host).await;
    }

    let mut upstream = TcpStream::connect((host.as_str(), port)).await?;
    let mut forwarded = format!("{method} {path} {version}\r\n");
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("proxy-connection:") || lower.starts_with("proxy-authorization:") {
            continue;
        }
        forwarded.push_str(line);
        forwarded.push_str("\r\n");
    }
    forwarded.push_str("Connection: close\r\n\r\n");
    upstream.write_all(forwarded.as_bytes()).await?;
    if !rest.is_empty() {
        upstream.write_all(rest).await?;
    }
    upstream.flush().await?;
    let _ = tokio::io::copy(&mut upstream, &mut client).await;
    Ok(())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_proxy_target(target: &str, head: &str) -> (String, String, u16, String) {
    if let Some(rest) = target.strip_prefix("http://") {
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let host = extract_host(authority);
        let port = authority
            .rsplit_once(':')
            .and_then(|(h, p)| {
                if h.contains(']') || !authority.starts_with('[') {
                    p.parse().ok()
                } else {
                    None
                }
            })
            .unwrap_or(80);
        return ("http".into(), host, port, path.to_string());
    }
    if let Some(rest) = target.strip_prefix("https://") {
        let authority = rest.split('/').next().unwrap_or(rest);
        return ("https".into(), extract_host(authority), 443, "/".into());
    }
    let host_header = head
        .lines()
        .skip(1)
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("host").then(|| v.trim())
        })
        .unwrap_or("");
    let host = extract_host(host_header);
    let port = host_header
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(80);
    ("http".into(), host, port, target.to_string())
}

async fn write_forbidden(client: &mut TcpStream, host: &str) -> std::io::Result<()> {
    let body = format!("[BLOCKED EGRESS: {host}]");
    let resp = format!(
        "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    client.write_all(resp.as_bytes()).await?;
    client.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blocks_external_http_and_connect_and_allows_loopback() {
        let events = Arc::new(Mutex::new(Vec::<VerifyStreamEvent>::new()));
        let sink_events = events.clone();
        let proxy = LoopbackEgressProxy::start(
            vec!["fonts.example".into()],
            Arc::new(move |ev| {
                sink_events.lock().unwrap().push(ev);
            }),
        )
        .await
        .unwrap();

        // Start a real loopback upstream server.
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = upstream.accept().await {
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });

        // Loopback GET succeeds.
        let mut c = TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
        c.write_all(
            format!("GET http://127.0.0.1:{upstream_port}/ping HTTP/1.1\r\nHost: 127.0.0.1:{upstream_port}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut resp = String::new();
        c.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(resp.ends_with("ok"), "{resp}");

        // External CONNECT is blocked with 403.
        let mut c2 = TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
        c2.write_all(b"CONNECT api.stripe.com:443 HTTP/1.1\r\nHost: api.stripe.com:443\r\n\r\n")
            .await
            .unwrap();
        let mut resp2 = String::new();
        c2.read_to_string(&mut resp2).await.unwrap();
        assert!(resp2.starts_with("HTTP/1.1 403 Forbidden"), "{resp2}");
        assert!(resp2.contains("[BLOCKED EGRESS: api.stripe.com]"), "{resp2}");

        // External POST to allowlisted host is still blocked (allowlist is GET/HEAD only).
        let mut c3 = TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
        c3.write_all(
            b"POST http://fonts.example/upload HTTP/1.1\r\nHost: fonts.example\r\nContent-Length: 0\r\n\r\n",
        )
        .await
        .unwrap();
        let mut resp3 = String::new();
        c3.read_to_string(&mut resp3).await.unwrap();
        assert!(resp3.starts_with("HTTP/1.1 403 Forbidden"), "{resp3}");

        assert!(proxy.blocked_hosts().contains(&"api.stripe.com".to_string()));
        assert!(proxy.blocked_hosts().contains(&"fonts.example".to_string()));
        let recorded = events.lock().unwrap();
        assert!(recorded.iter().any(|ev| matches!(
            ev,
            VerifyStreamEvent::EgressBlocked { host, source, .. }
            if host == "api.stripe.com" && source == "process"
        )));
    }
}
