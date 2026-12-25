//! The handshake: the first message of a connection, and nothing else is read until
//! it succeeds.
//!
//! Every failure is a refusal, sent with a reason and then a closed socket, and
//! every refusal counts against the address. The reasons are kept distinct where
//! the client can act on them (a wrong protocol, a spent code), and merged where
//! telling them apart would help a guesser (an unknown device and a wrong token).

use std::cell::RefCell;
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use crate::connection::{Ws, HANDSHAKE_TIMEOUT};
use crate::protocol::{
    ClientMessage, DeviceId, HostInfo, Refusal, ServerMessage, PROTOCOL_VERSION,
};
use crate::shared::{LiveGuard, Shared};
use crate::writer::encode;

/// Overall bound on `handshake::run` so a peer that stalls while reading a
/// refusal or response cannot hold a handshake permit indefinitely.
const HANDSHAKE_OVERALL_TIMEOUT: Duration = Duration::from_secs(15);

tokio::task_local! {
    static HANDSHAKE_PERMIT: RefCell<Option<(OwnedSemaphorePermit, Box<dyn Send>)>>;
}

/// Attaches a handshake concurrency permit and optional per-IP guard to the
/// current task until [`run`] finishes (or the task is dropped).
pub(crate) fn scope_permit<F: Future, G: Send + 'static>(
    permit: OwnedSemaphorePermit,
    ip_guard: G,
    fut: F,
) -> impl Future<Output = F::Output> {
    HANDSHAKE_PERMIT.scope(RefCell::new(Some((permit, Box::new(ip_guard)))), fut)
}

struct PermitGuard;

impl Drop for PermitGuard {
    fn drop(&mut self) {
        let _ = HANDSHAKE_PERMIT.try_with(|slot| {
            let permit = slot.borrow_mut().take();
            drop(permit);
        });
    }
}

/// Runs the handshake. `Some` when the device is admitted; the guard keeps the
/// connection registered for revoke for as long as it is held.
pub(crate) async fn run(
    ws: &mut Ws,
    shared: &Arc<Shared>,
    peer: IpAddr,
    token: &CancellationToken,
) -> Option<LiveGuard> {
    let _permit = PermitGuard;
    match timeout(
        HANDSHAKE_OVERALL_TIMEOUT,
        run_inner(ws, shared, peer, token),
    )
    .await
    {
        Ok(guard) => guard,
        Err(_) => {
            shared.limiter.record(peer, Instant::now());
            tracing::debug!(%peer, "handshake timed out");
            None
        }
    }
}

async fn run_inner(
    ws: &mut Ws,
    shared: &Arc<Shared>,
    peer: IpAddr,
    token: &CancellationToken,
) -> Option<LiveGuard> {
    // Checked before anything is read: an address that has failed enough gets one
    // refusal and nothing it sends is parsed.
    if shared.limiter.blocked(peer, Instant::now()) {
        refuse(ws, shared, peer, Refusal::TooManyAttempts).await;
        return None;
    }
    let Some(message) = first_message(ws).await else {
        refuse(ws, shared, peer, Refusal::HandshakeExpected).await;
        return None;
    };
    // Re-checked after reading the first message so concurrent handshakes from the
    // same IP cannot race past the pre-read check and verify credentials.
    if shared.limiter.blocked(peer, Instant::now()) {
        refuse(ws, shared, peer, Refusal::TooManyAttempts).await;
        return None;
    }
    // A request is not a handshake, however well formed.
    let protocol = match &message {
        ClientMessage::Pair { protocol, .. } | ClientMessage::Hello { protocol, .. } => *protocol,
        ClientMessage::Request { .. } => {
            refuse(ws, shared, peer, Refusal::HandshakeExpected).await;
            return None;
        }
    };
    // Before the token or the code is looked at: an old client should be told to
    // update, not refused for a credential it could never have got right.
    if protocol != PROTOCOL_VERSION {
        refuse(
            ws,
            shared,
            peer,
            Refusal::ProtocolMismatch {
                server: PROTOCOL_VERSION,
            },
        )
        .await;
        return None;
    }
    match message {
        ClientMessage::Pair {
            code, device_name, ..
        } => pair(ws, shared, peer, token, &code, &device_name).await,
        ClientMessage::Hello {
            device_id,
            token: device_token,
            ..
        } => hello(ws, shared, peer, token, &device_id, &device_token).await,
        // Requests were turned away above.
        ClientMessage::Request { .. } => None,
    }
}

async fn pair(
    ws: &mut Ws,
    shared: &Arc<Shared>,
    peer: IpAddr,
    token: &CancellationToken,
    code: &str,
    device_name: &str,
) -> Option<LiveGuard> {
    let Some(_ticket) = shared.limiter.try_begin_verify(peer, Instant::now()) else {
        refuse(ws, shared, peer, Refusal::TooManyAttempts).await;
        return None;
    };
    if !shared.pairing.redeem(code) {
        refuse(ws, shared, peer, Refusal::PairingFailed).await;
        return None;
    }
    let (device, device_token) = match shared.devices.register(device_name) {
        Ok(registered) => registered,
        Err(e) => {
            // The host's fault, not the phone's, so it is not a refusal. The code is
            // spent and the phone is told nothing beyond the closed socket; the cause
            // is in the host's log.
            tracing::error!(error = %e, "could not record a paired device");
            let _ = ws.close(None).await;
            return None;
        }
    };
    let Some(live) = shared.register(&device, token.clone()) else {
        refuse(ws, shared, peer, Refusal::Unauthorized).await;
        return None;
    };
    tracing::info!(device = %device.0, "device paired");
    send(
        ws,
        &ServerMessage::Paired {
            device_id: device,
            token: device_token,
            host: host_info(shared),
        },
    )
    .await;
    Some(live)
}

async fn hello(
    ws: &mut Ws,
    shared: &Arc<Shared>,
    peer: IpAddr,
    token: &CancellationToken,
    device: &DeviceId,
    device_token: &str,
) -> Option<LiveGuard> {
    let Some(_ticket) = shared.limiter.try_begin_verify(peer, Instant::now()) else {
        refuse(ws, shared, peer, Refusal::TooManyAttempts).await;
        return None;
    };
    if !shared.devices.verify(device, device_token) {
        refuse(ws, shared, peer, Refusal::Unauthorized).await;
        return None;
    }
    // Verified just now, yet revoked before it could register: the same answer as a
    // wrong token, because to the phone that is what it is.
    let Some(live) = shared.register(device, token.clone()) else {
        refuse(ws, shared, peer, Refusal::Unauthorized).await;
        return None;
    };
    tracing::debug!(device = %device.0, "device connected");
    send(
        ws,
        &ServerMessage::Welcome {
            host: host_info(shared),
        },
    )
    .await;
    Some(live)
}

/// The first message, if it is a text frame that parses within the handshake time.
async fn first_message(ws: &mut Ws) -> Option<ClientMessage> {
    let frame = timeout(HANDSHAKE_TIMEOUT, ws.next()).await.ok()?;
    let Message::Text(text) = frame?.ok()? else {
        return None;
    };
    serde_json::from_str(text.as_str()).ok()
}

/// Sends the refusal and closes. Every refusal except `TooManyAttempts` counts
/// against the address; recording `TooManyAttempts` would extend the lockout
/// window indefinitely and grow the limiter history without bound.
async fn refuse(ws: &mut Ws, shared: &Shared, peer: IpAddr, reason: Refusal) {
    if !matches!(reason, Refusal::TooManyAttempts) {
        shared.limiter.record(peer, Instant::now());
    }
    tracing::debug!(%peer, ?reason, "handshake refused");
    send(ws, &ServerMessage::Refused { reason }).await;
    let _ = ws.close(None).await;
}

async fn send(ws: &mut Ws, message: &ServerMessage) {
    if let Some(frame) = encode(message) {
        // A failed write means the phone is already gone; the caller closes anyway.
        let _ = ws.send(frame).await;
    }
}

fn host_info(shared: &Shared) -> HostInfo {
    HostInfo {
        name: shared.host.name(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        protocol: PROTOCOL_VERSION,
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::watch;
    use tokio_rustls::client::TlsStream;
    use tokio_rustls::{TlsAcceptor, TlsConnector};
    use tokio_tungstenite::{accept_async, client_async, WebSocketStream};
    use yaca_core::event::AgentEvent;
    use yaca_core::id::SessionId;
    use yaca_core::usage::ModelInfo;
    use yaca_core::SessionMeta;

    use super::*;
    use crate::devices::Devices;
    use crate::files::TestDir;
    use crate::host::{Host, LiveChat};
    use crate::limit::{MAX_FAILURES, WINDOW};
    use crate::pairing::Pairing;
    use crate::protocol::Startup;
    use crate::tls::{fingerprint, Identity};

    struct DummyHost {
        changed: watch::Sender<u64>,
    }

    impl DummyHost {
        fn new() -> Arc<Self> {
            let (changed, _) = watch::channel(0);
            Arc::new(Self { changed })
        }
    }

    #[async_trait::async_trait]
    impl Host for DummyHost {
        fn name(&self) -> String {
            "test-host".into()
        }

        fn projects(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }

        fn sessions(&self, _project: &str) -> Result<Vec<SessionMeta>, String> {
            Ok(Vec::new())
        }

        fn feed(&self, _project: &str, _session: &SessionId) -> Result<Vec<AgentEvent>, String> {
            Ok(Vec::new())
        }

        fn models(&self) -> Result<Vec<ModelInfo>, String> {
            Ok(Vec::new())
        }

        async fn open_chat(
            &self,
            _project: &str,
            _resume: Option<SessionId>,
            _startup: Option<Startup>,
        ) -> Result<LiveChat, String> {
            Err("unused".into())
        }

        fn live_chats(&self) -> Vec<LiveChat> {
            Vec::new()
        }

        fn chat(&self, _session: &SessionId) -> Option<LiveChat> {
            None
        }

        async fn close_chat(&self, _session: &SessionId) -> Result<(), String> {
            Ok(())
        }

        fn chats_changed(&self) -> watch::Receiver<u64> {
            self.changed.subscribe()
        }
    }

    #[derive(Debug)]
    struct PinnedCert {
        fingerprint: String,
        provider: Arc<CryptoProvider>,
    }

    impl ServerCertVerifier for PinnedCert {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            if fingerprint(end_entity.as_ref()) == self.fingerprint {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::General("unexpected certificate".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls12_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    fn client_tls_config(cert_fingerprint: &str) -> Arc<ClientConfig> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(PinnedCert {
            fingerprint: cert_fingerprint.to_string(),
            provider: Arc::clone(&provider),
        });
        Arc::new(
            ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth(),
        )
    }

    async fn ws_pair(
        listener: &TcpListener,
        server_tls: Arc<rustls::ServerConfig>,
        client_tls: Arc<ClientConfig>,
    ) -> (Ws, WebSocketStream<TlsStream<TcpStream>>) {
        let addr = listener.local_addr().unwrap();
        let (accept_res, connect_res) = tokio::join!(listener.accept(), TcpStream::connect(addr));
        let (server_tcp, _) = accept_res.unwrap();
        let client_tcp = connect_res.unwrap();
        let acceptor = TlsAcceptor::from(server_tls);
        let connector = TlsConnector::from(client_tls);
        let name = ServerName::try_from("yaca.local").unwrap();

        tokio::join!(
            async {
                let tls = acceptor.accept(server_tcp).await.unwrap();
                accept_async(tls).await.unwrap()
            },
            async {
                let tls = connector.connect(name, client_tcp).await.unwrap();
                client_async("wss://yaca.local/", tls).await.unwrap().0
            }
        )
    }

    async fn send_client_msg(
        ws: &mut WebSocketStream<TlsStream<TcpStream>>,
        message: &ClientMessage,
    ) {
        let text = serde_json::to_string(message).unwrap();
        ws.send(Message::text(text)).await.unwrap();
    }

    async fn read_server_msg(ws: &mut WebSocketStream<TlsStream<TcpStream>>) -> ServerMessage {
        while let Some(frame) = ws.next().await {
            if let Message::Text(text) = frame.unwrap() {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
        panic!("connection closed without a server message");
    }

    fn setup(dir: &TestDir) -> (Arc<Shared>, Arc<ClientConfig>) {
        let identity = Identity::load_or_create(dir.path()).unwrap();
        let tls = identity.server_config().unwrap();
        let fp = identity.fingerprint().to_string();
        let shared = Arc::new(Shared::new(
            DummyHost::new(),
            Devices::load(dir.path()),
            Pairing::new(),
            tls,
            fp.clone(),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
        ));
        (shared, client_tls_config(&fp))
    }

    #[tokio::test]
    async fn too_many_attempts_does_not_extend_lockout_or_record_failures() {
        let dir = TestDir::new();
        let (shared, client_tls) = setup(&dir);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);

        // Pre-populate MAX_FAILURES entries near the end of the 60s window.
        let near_expiry = Instant::now()
            .checked_sub(WINDOW - Duration::from_millis(800))
            .expect("system uptime exceeds 60s limiter window");
        for _ in 0..MAX_FAILURES {
            shared.limiter.record(peer, near_expiry);
        }
        assert!(shared.limiter.blocked(peer, Instant::now()));

        // Send MAX_FAILURES + 2 attempts while blocked; none of these
        // TooManyAttempts refusals may record fresh entries in the limiter.
        for _ in 0..(MAX_FAILURES + 2) {
            let (mut server_ws, mut client_ws) =
                ws_pair(&listener, Arc::clone(&shared.tls), Arc::clone(&client_tls)).await;
            let token = CancellationToken::new();
            let guard = run(&mut server_ws, &shared, peer, &token).await;
            assert!(guard.is_none());
            assert_eq!(
                read_server_msg(&mut client_ws).await,
                ServerMessage::Refused {
                    reason: Refusal::TooManyAttempts,
                }
            );
        }

        // Wait past the original window expiry; if TooManyAttempts had recorded
        // new timestamps, the peer would still be locked out for ~60s.
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(!shared.limiter.blocked(peer, Instant::now()));
    }

    #[tokio::test]
    async fn concurrent_open_handshakes_are_throttled_after_limit() {
        let dir = TestDir::new();
        let (shared, client_tls) = setup(&dir);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let (device_id, valid_token) = shared.devices.register("Phone").unwrap();

        let total = MAX_FAILURES + 3;
        let mut server_tasks = Vec::with_capacity(total);
        let mut clients = Vec::with_capacity(total);

        // Open all connections and start `handshake::run` concurrently so every
        // connection passes the pre-read check while the limiter is still empty.
        for _ in 0..total {
            let (mut server_ws, client_ws) =
                ws_pair(&listener, Arc::clone(&shared.tls), Arc::clone(&client_tls)).await;
            let shared_clone = Arc::clone(&shared);
            let token = CancellationToken::new();
            server_tasks.push(tokio::spawn(async move {
                run(&mut server_ws, &shared_clone, peer, &token)
                    .await
                    .is_some()
            }));
            clients.push(client_ws);
        }

        // Let every spawned task pass the pre-read gate and wait on `first_message`.
        tokio::time::sleep(Duration::from_millis(50)).await;

        let mut remaining_clients = clients.split_off(MAX_FAILURES);
        let mut remaining_tasks = server_tasks.split_off(MAX_FAILURES);

        // Trip the limiter with MAX_FAILURES bad credentials on the first batch.
        for (mut client, task) in clients.into_iter().zip(server_tasks) {
            send_client_msg(
                &mut client,
                &ClientMessage::Hello {
                    device_id: device_id.clone(),
                    token: "wrong-token".into(),
                    protocol: PROTOCOL_VERSION,
                },
            )
            .await;
            assert!(!task.await.unwrap());
            assert_eq!(
                read_server_msg(&mut client).await,
                ServerMessage::Refused {
                    reason: Refusal::Unauthorized,
                }
            );
        }

        // Even with valid credentials, the already-open connections must be
        // stopped by the post-read limiter re-check.
        for (client, task) in remaining_clients.iter_mut().zip(remaining_tasks.drain(..)) {
            send_client_msg(
                client,
                &ClientMessage::Hello {
                    device_id: device_id.clone(),
                    token: valid_token.clone(),
                    protocol: PROTOCOL_VERSION,
                },
            )
            .await;
            assert!(!task.await.unwrap());
            assert_eq!(
                read_server_msg(client).await,
                ServerMessage::Refused {
                    reason: Refusal::TooManyAttempts,
                }
            );
        }
    }
}
