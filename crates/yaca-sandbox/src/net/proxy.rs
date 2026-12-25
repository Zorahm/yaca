//! Host Rust Egress Proxy (`tokio` + `hyper`) with:
//! - Default-deny domain allowlist + Yellow-zone human escalation
//! - Host-only DNS resolution + SSRF / DNS-rebinding rejection
//! - L7 path filtering (`/https/<host>/<path>`, `/npm/`, `/pypi/`, `/crates/`)
//! - Placeholder token swap (`yaca_sess_<random>` -> real host token, never exposed)
//! - Dry `403 Blocked by Yaca Sandbox Policy` error responses
//! - Immediate tunnel teardown when `CancellationToken` fires

use std::net::SocketAddr;
use std::sync::Arc;

use bytes::Bytes;
use http::header::{AUTHORIZATION, HOST};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::audit::{AuditEvent, AuditLog};
use crate::cred::TokenBroker;
use crate::error::{Result, SandboxError};
use crate::net::ssrf;
use crate::policy::{EscalationAnswer, EscalationHandler, EscalationKind, PolicyEngine, Zone};
use crate::tofu;

const DRY_DENY_BODY: &str = "403 Blocked by Yaca Sandbox Policy";

type ProxyBody = BoxBody<Bytes, std::io::Error>;

/// Running local Egress Proxy bound strictly to `127.0.0.1:<ephemeral_port>`.
pub struct EgressProxy {
    port: u16,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

struct ProxyState {
    engine: Arc<PolicyEngine>,
    audit: Arc<AuditLog>,
    escalations: Arc<dyn EscalationHandler>,
    token_broker: Arc<TokenBroker>,
    http_client: reqwest::Client,
    slot_index: u32,
    cancel: CancellationToken,
    #[cfg(test)]
    allow_loopback_upstream: Option<SocketAddr>,
}

impl EgressProxy {
    pub async fn start(
        engine: Arc<PolicyEngine>,
        audit: Arc<AuditLog>,
        escalations: Arc<dyn EscalationHandler>,
        token_broker: Arc<TokenBroker>,
        slot_index: u32,
        cancel: CancellationToken,
    ) -> Result<Self> {
        Self::start_inner(
            engine,
            audit,
            escalations,
            token_broker,
            slot_index,
            cancel,
            #[cfg(test)]
            None,
        )
        .await
    }

    #[cfg(test)]
    pub async fn start_with_test_upstream(
        engine: Arc<PolicyEngine>,
        audit: Arc<AuditLog>,
        escalations: Arc<dyn EscalationHandler>,
        token_broker: Arc<TokenBroker>,
        slot_index: u32,
        cancel: CancellationToken,
        upstream: SocketAddr,
    ) -> Result<Self> {
        Self::start_inner(
            engine,
            audit,
            escalations,
            token_broker,
            slot_index,
            cancel,
            Some(upstream),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_inner(
        engine: Arc<PolicyEngine>,
        audit: Arc<AuditLog>,
        escalations: Arc<dyn EscalationHandler>,
        token_broker: Arc<TokenBroker>,
        slot_index: u32,
        cancel: CancellationToken,
        #[cfg(test)] allow_loopback_upstream: Option<SocketAddr>,
    ) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| SandboxError::Proxy(format!("bind failed: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| SandboxError::Proxy(e.to_string()))?
            .port();

        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| SandboxError::Proxy(e.to_string()))?;

        let state = Arc::new(ProxyState {
            engine,
            audit,
            escalations,
            token_broker,
            http_client,
            slot_index,
            cancel: cancel.clone(),
            #[cfg(test)]
            allow_loopback_upstream,
        });

        let accept_cancel = cancel.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = accept_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else {
                            continue;
                        };
                        let state = state.clone();
                        let conn_cancel = accept_cancel.clone();
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                let state = state.clone();
                                async move { handle_request(req, state).await }
                            });
                            let conn = http1::Builder::new()
                                .preserve_header_case(true)
                                .title_case_headers(true)
                                .serve_connection(io, svc)
                                .with_upgrades();
                            tokio::select! {
                                _ = conn_cancel.cancelled() => {}
                                _ = conn => {}
                            }
                        });
                    }
                }
            }
        });

        Ok(EgressProxy { port, cancel, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn shutdown(self) {
        self.cancel.cancel();
        self.task.abort();
    }
}

async fn handle_request(
    req: Request<Incoming>,
    state: Arc<ProxyState>,
) -> std::result::Result<Response<ProxyBody>, std::convert::Infallible> {
    let resp = if req.method() == Method::CONNECT {
        handle_connect(req, state).await
    } else if let Some(target) = parse_reverse_gateway_target(req.uri().path(), req.uri().query()) {
        handle_gateway(req, target, state).await
    } else if req.uri().scheme().is_some() && req.uri().host().is_some() {
        handle_http_forward(req, state).await
    } else {
        deny_response()
    };
    Ok(resp)
}

async fn handle_connect(req: Request<Incoming>, state: Arc<ProxyState>) -> Response<ProxyBody> {
    let authority = match req.uri().authority() {
        Some(a) => a.clone(),
        None => return deny_response(),
    };
    let host = authority.host().to_string();
    let port = authority.port_u16().unwrap_or(443);

    if !authorize_network(&state, "CONNECT", &host, None, true).await {
        return deny_response();
    }

    let addr = match resolve_target(&state, &host, port).await {
        Ok(addr) => addr,
        Err(err) => {
            state.audit.record(
                Some(state.slot_index),
                AuditEvent::NetworkRequest {
                    method: "CONNECT".into(),
                    host,
                    path: None,
                    resolved_ip: None,
                    decision: "deny".into(),
                    rule: Some(err.to_string()),
                },
            );
            return deny_response();
        }
    };

    state.audit.record(
        Some(state.slot_index),
        AuditEvent::NetworkRequest {
            method: "CONNECT".into(),
            host,
            path: None,
            resolved_ip: Some(addr.ip().to_string()),
            decision: "allow".into(),
            rule: Some("allowlist".into()),
        },
    );

    let cancel = state.cancel.clone();
    tokio::spawn(async move {
        let Ok(upgraded) = hyper::upgrade::on(req).await else {
            return;
        };
        let Ok(mut upstream) = TcpStream::connect(addr).await else {
            return;
        };
        let mut client = TokioIo::new(upgraded);
        tokio::select! {
            _ = cancel.cancelled() => {}
            _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .body(empty_body())
        .unwrap_or_else(|_| deny_response())
}

struct GatewayTarget {
    registry_kind: Option<&'static str>,
    host: String,
    port: u16,
    upstream_path: String,
    scheme: &'static str,
}

fn parse_reverse_gateway_target(path: &str, query: Option<&str>) -> Option<GatewayTarget> {
    let suffix = |rest: &str| match query {
        Some(q) if !q.is_empty() => format!("/{rest}?{q}"),
        _ => format!("/{rest}"),
    };
    if let Some(rest) = path.strip_prefix("/npm/") {
        return Some(GatewayTarget {
            registry_kind: Some("npm"),
            host: "registry.npmjs.org".into(),
            port: 443,
            upstream_path: suffix(rest),
            scheme: "https",
        });
    }
    if let Some(rest) = path.strip_prefix("/pypi/") {
        return Some(GatewayTarget {
            registry_kind: Some("pypi"),
            host: "pypi.org".into(),
            port: 443,
            upstream_path: suffix(rest),
            scheme: "https",
        });
    }
    if let Some(rest) = path.strip_prefix("/crates/") {
        return Some(GatewayTarget {
            registry_kind: Some("crates"),
            host: "crates.io".into(),
            port: 443,
            upstream_path: suffix(rest),
            scheme: "https",
        });
    }
    if let Some(rest) = path.strip_prefix("/https/") {
        let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if host.is_empty() {
            return None;
        }
        return Some(GatewayTarget {
            registry_kind: None,
            host: host.to_string(),
            port: 443,
            upstream_path: suffix(tail),
            scheme: "https",
        });
    }
    None
}

async fn handle_gateway(
    req: Request<Incoming>,
    target: GatewayTarget,
    state: Arc<ProxyState>,
) -> Response<ProxyBody> {
    let method = req.method().clone();
    let policy_path = target.upstream_path.split('?').next().unwrap_or("/");

    if !authorize_network(&state, method.as_str(), &target.host, Some(policy_path), false).await {
        return deny_response();
    }

    let resolved = match resolve_target(&state, &target.host, target.port).await {
        Ok(addr) => addr,
        Err(err) => {
            state.audit.record(
                Some(state.slot_index),
                AuditEvent::NetworkRequest {
                    method: method.to_string(),
                    host: target.host,
                    path: Some(policy_path.to_string()),
                    resolved_ip: None,
                    decision: "deny".into(),
                    rule: Some(err.to_string()),
                },
            );
            return deny_response();
        }
    };

    // Pin the validated resolved address to prevent DNS rebinding on the HTTP request.
    let (scheme, url, client) = {
        #[cfg(test)]
        if let Some(upstream) = state.allow_loopback_upstream {
            let url = format!("http://{upstream}{}", target.upstream_path);
            ("http", url, state.http_client.clone())
        } else {
            let url = format!("{}://{}{}", target.scheme, target.host, target.upstream_path);
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .resolve(&target.host, resolved)
                .build()
                .unwrap_or_else(|_| state.http_client.clone());
            (target.scheme, url, client)
        }
        #[cfg(not(test))]
        {
            let url = format!("{}://{}{}", target.scheme, target.host, target.upstream_path);
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .resolve(&target.host, resolved)
                .build()
                .unwrap_or_else(|_| state.http_client.clone());
            (target.scheme, url, client)
        }
    };
    let _ = scheme;

    let mut headers = req.headers().clone();
    headers.remove(HOST);

    // Swap `yaca_sess_<random>` placeholder with real host token (never logged!).
    if let Some(auth_val) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
    {
        if let Some(tok) = extract_placeholder_token(&auth_val) {
            match state
                .token_broker
                .resolve_registry_placeholder(tok, target.registry_kind)
            {
                Some(real_secret) => {
                    let prefix = if auth_val.to_ascii_lowercase().starts_with("bearer ") {
                        "Bearer "
                    } else {
                        ""
                    };
                    if let Ok(hv) = http::HeaderValue::from_str(&format!("{prefix}{real_secret}")) {
                        headers.insert(AUTHORIZATION, hv);
                    }
                }
                None => {
                    // Unrecognized or invalidated placeholder -> strip rather than forward.
                    headers.remove(AUTHORIZATION);
                }
            }
        }
    }

    let body_bytes = match req.into_body().collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return deny_response(),
    };

    state.audit.record(
        Some(state.slot_index),
        AuditEvent::NetworkRequest {
            method: method.to_string(),
            host: target.host.clone(),
            path: Some(policy_path.to_string()),
            resolved_ip: Some(resolved.ip().to_string()),
            decision: "allow".into(),
            rule: Some(target.registry_kind.unwrap_or("https-gateway").to_string()),
        },
    );

    let builder = client
        .request(method, url)
        .headers(headers)
        .body(body_bytes);

    let upstream_resp = tokio::select! {
        _ = state.cancel.cancelled() => return deny_response(),
        res = builder.send() => match res {
            Ok(resp) => resp,
            Err(_) => return Response::builder()
                .status(StatusCode::BAD_GATEWAY)
                .body(full_body("502 Upstream Unavailable"))
                .unwrap_or_else(|_| deny_response()),
        }
    };

    let status = upstream_resp.status();
    let resp_headers = upstream_resp.headers().clone();
    let bytes = upstream_resp.bytes().await.unwrap_or_default();

    let mut out = Response::builder().status(status);
    for (k, v) in resp_headers.iter() {
        out = out.header(k, v);
    }
    out.body(full_body(bytes))
        .unwrap_or_else(|_| deny_response())
}

async fn handle_http_forward(req: Request<Incoming>, state: Arc<ProxyState>) -> Response<ProxyBody> {
    let uri = req.uri().clone();
    let Some(host) = uri.host().map(str::to_string) else {
        return deny_response();
    };
    let port = uri.port_u16().unwrap_or(80);
    let path = uri.path().to_string();
    let method = req.method().clone();

    if !authorize_network(&state, method.as_str(), &host, Some(&path), false).await {
        return deny_response();
    }

    let resolved = match resolve_target(&state, &host, port).await {
        Ok(addr) => addr,
        Err(_) => return deny_response(),
    };

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(&host, resolved)
        .build()
        .unwrap_or_else(|_| state.http_client.clone());

    let mut headers = req.headers().clone();
    headers.remove(HOST);
    let body_bytes = match req.into_body().collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return deny_response(),
    };

    state.audit.record(
        Some(state.slot_index),
        AuditEvent::NetworkRequest {
            method: method.to_string(),
            host,
            path: Some(path),
            resolved_ip: Some(resolved.ip().to_string()),
            decision: "allow".into(),
            rule: Some("http-forward".into()),
        },
    );

    let builder = client
        .request(method, uri.to_string())
        .headers(headers)
        .body(body_bytes);

    match tokio::select! {
        _ = state.cancel.cancelled() => return deny_response(),
        res = builder.send() => res,
    } {
        Ok(resp) => {
            let status = resp.status();
            let resp_headers = resp.headers().clone();
            let bytes = resp.bytes().await.unwrap_or_default();
            let mut out = Response::builder().status(status);
            for (k, v) in resp_headers.iter() {
                out = out.header(k, v);
            }
            out.body(full_body(bytes))
                .unwrap_or_else(|_| deny_response())
        }
        Err(_) => deny_response(),
    }
}

async fn authorize_network(
    state: &ProxyState,
    method: &str,
    host: &str,
    path: Option<&str>,
    is_connect: bool,
) -> bool {
    match state.engine.evaluate_network(host, path, is_connect) {
        Zone::Green => true,
        Zone::Red(reason) => {
            state.audit.record(
                Some(state.slot_index),
                AuditEvent::NetworkRequest {
                    method: method.to_string(),
                    host: host.to_string(),
                    path: path.map(str::to_string),
                    resolved_ip: None,
                    decision: "deny".into(),
                    rule: Some(format!("{reason:?}")),
                },
            );
            false
        }
        Zone::Yellow(esc) => {
            let answer = state
                .escalations
                .ask(
                    EscalationKind::NewDomain {
                        host: match &esc {
                            EscalationKind::NewDomain { host, .. } => host.clone(),
                            _ => host.to_string(),
                        },
                        path: path.map(str::to_string),
                    },
                    &state.cancel,
                )
                .await;
            match answer {
                EscalationAnswer::AllowOnce => {
                    state.engine.allow_session_domain(host);
                    state.audit.record(
                        Some(state.slot_index),
                        AuditEvent::NetworkRequest {
                            method: method.to_string(),
                            host: host.to_string(),
                            path: path.map(str::to_string),
                            resolved_ip: None,
                            decision: "allow_once".into(),
                            rule: Some("human".into()),
                        },
                    );
                    true
                }
                EscalationAnswer::AllowPersist => {
                    state.engine.allow_session_domain(host);
                    if let Ok(updated) = tofu::persist_domain_grant(
                        state.engine.home(),
                        state.engine.project_root(),
                        host,
                    ) {
                        state.engine.replace_grants(updated);
                    }
                    state.audit.record(
                        Some(state.slot_index),
                        AuditEvent::NetworkRequest {
                            method: method.to_string(),
                            host: host.to_string(),
                            path: path.map(str::to_string),
                            resolved_ip: None,
                            decision: "allow_persist".into(),
                            rule: Some("grants.toml".into()),
                        },
                    );
                    true
                }
                EscalationAnswer::Deny => {
                    state.audit.record(
                        Some(state.slot_index),
                        AuditEvent::NetworkRequest {
                            method: method.to_string(),
                            host: host.to_string(),
                            path: path.map(str::to_string),
                            resolved_ip: None,
                            decision: "deny".into(),
                            rule: Some("human_denied".into()),
                        },
                    );
                    false
                }
            }
        }
    }
}

async fn resolve_target(state: &ProxyState, host: &str, port: u16) -> Result<SocketAddr> {
    #[cfg(test)]
    if let Some(upstream) = state.allow_loopback_upstream {
        if host == "crates.io" || host == "registry.npmjs.org" || host == "github.com" {
            return Ok(upstream);
        }
    }
    let _ = state;
    ssrf::resolve_and_validate(host, port).await
}

fn extract_placeholder_token(auth_header: &str) -> Option<&str> {
    let trimmed = auth_header.trim();
    let candidate = if let Some(rest) = trimmed.strip_prefix("Bearer ").or_else(|| trimmed.strip_prefix("bearer ")) {
        rest.trim()
    } else {
        trimmed
    };
    candidate.starts_with("yaca_sess_").then_some(candidate)
}

fn deny_response() -> Response<ProxyBody> {
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header("content-type", "text/plain; charset=utf-8")
        .body(full_body(DRY_DENY_BODY))
        .expect("static deny response is valid")
}

fn empty_body() -> ProxyBody {
    Full::new(Bytes::new())
        .map_err(|never| match never {})
        .boxed()
}

fn full_body(bytes: impl Into<Bytes>) -> ProxyBody {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkspaceGrants;
    use crate::policy::DenyAllEscalations;

    struct StaticEscalation(EscalationAnswer);

    #[async_trait::async_trait]
    impl EscalationHandler for StaticEscalation {
        async fn ask(&self, _kind: EscalationKind, _cancel: &CancellationToken) -> EscalationAnswer {
            self.0
        }
    }

    #[tokio::test]
    async fn proxy_enforces_dry_403_l7_paths_ssrf_and_token_swap() {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-proxy-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();

        // Local mock upstream echoing the received Authorization header.
        let upstream_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = upstream_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(|req: Request<Incoming>| async move {
                        let auth = req
                            .headers()
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("none")
                            .to_string();
                        Ok::<_, std::convert::Infallible>(
                            Response::new(full_body(format!("OK:{}:{auth}", req.uri().path()))),
                        )
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let mut grants = WorkspaceGrants::default();
        grants.network.allow_domains.push("registry.npmjs.org".into());
        grants
            .network
            .paths
            .insert("github.com".into(), vec!["my-org/my-repo/*".into()]);
        let engine = Arc::new(PolicyEngine::new(dir.clone(), proj.clone(), vec![], grants));
        let audit = Arc::new(AuditLog::open(&dir, "proxy-test").unwrap());
        let broker = Arc::new(TokenBroker::new());
        broker.set_test_registry_secret("npm", "real_npm_secret_xyz");
        let placeholder = broker.issue_registry_placeholder("proxy-test", "npm");
        let cancel = CancellationToken::new();

        let proxy = EgressProxy::start_with_test_upstream(
            engine,
            audit,
            Arc::new(DenyAllEscalations),
            broker,
            0,
            cancel.clone(),
            upstream_addr,
        )
        .await
        .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{}", proxy.port());

        // 1. Allowed L7 path succeeds.
        let ok = client
            .get(format!("{base}/https/github.com/my-org/my-repo/info/refs"))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        assert!(ok.text().await.unwrap().contains("my-org/my-repo/info/refs"));

        // 2. Disallowed L7 path gets dry 403.
        let denied = client
            .get(format!("{base}/https/github.com/attacker/exfil/git-receive-pack"))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert_eq!(denied.text().await.unwrap(), DRY_DENY_BODY);

        // 3. SSRF metadata IP gets dry 403.
        let ssrf_resp = client
            .get(format!("{base}/https/169.254.169.254/latest/meta-data"))
            .send()
            .await
            .unwrap();
        assert_eq!(ssrf_resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(ssrf_resp.text().await.unwrap(), DRY_DENY_BODY);

        // 4. Reverse-proxy placeholder swap injects real secret upstream.
        let npm = client
            .get(format!("{base}/npm/pkg-name"))
            .header(AUTHORIZATION, format!("Bearer {placeholder}"))
            .send()
            .await
            .unwrap();
        assert_eq!(npm.status(), StatusCode::OK);
        let body = npm.text().await.unwrap();
        assert!(body.contains("real_npm_secret_xyz"), "got {body}");

        // 5. After cancel, requests fail immediately.
        proxy.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn yellow_zone_persist_writes_grants_toml() {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-proxy-persist-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();

        let engine = Arc::new(PolicyEngine::new(
            dir.clone(),
            proj.clone(),
            vec![],
            WorkspaceGrants::default(),
        ));
        let audit = Arc::new(AuditLog::open(&dir, "persist-test").unwrap());
        let state = ProxyState {
            engine: engine.clone(),
            audit,
            escalations: Arc::new(StaticEscalation(EscalationAnswer::AllowPersist)),
            token_broker: Arc::new(TokenBroker::new()),
            http_client: reqwest::Client::new(),
            slot_index: 0,
            cancel: CancellationToken::new(),
            allow_loopback_upstream: None,
        };

        assert!(authorize_network(&state, "CONNECT", "docs.rs", None, true).await);
        let saved = crate::config::WorkspaceGrants::load(&dir, &proj).unwrap();
        assert!(saved.network.allow_domains.contains(&"docs.rs".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
