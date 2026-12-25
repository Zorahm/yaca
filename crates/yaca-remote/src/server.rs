//! The server a host runs: the listening socket, the accept loop, and the few
//! operations the host's window or CLI needs: pairing, the device list, revoke, stop.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::addresses::advertised_addresses;
use crate::connection;
use crate::devices::{DeviceSummary, Devices};
use crate::error::Error;
use crate::handshake;
use crate::host::Host;
use crate::pairing::{offer_uri, Pairing, PairingOffer};
use crate::protocol::DeviceId;
use crate::shared::Shared;
use crate::tls::Identity;

/// How long the accept loop waits after a failed accept. A full descriptor table
/// fails every accept, and retrying at once would spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// Maximum number of connections simultaneously inside TLS/WebSocket upgrade
/// or handshake. Completed sessions release their permit before entering the
/// message loop so long-lived clients do not exhaust handshake slots.
const MAX_CONCURRENT_HANDSHAKES: usize = 64;
/// Cap concurrent handshakes per source IP so a single peer cannot exhaust
/// all 64 handshake slots for legitimate phones on the LAN.
const MAX_CONCURRENT_HANDSHAKES_PER_IP: usize = 8;
/// How often live connections poll `devices.json` for revocations issued in
/// another process (e.g. Desktop vs `yaca serve`).
const REVOCATION_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Where and how the server listens.
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// The remote directory, `settings::remote_dir(config_dir)`: the certificate,
    /// the devices and the settings live here.
    pub dir: PathBuf,
    /// The port to listen on. 0 picks any free port, which the tests use.
    pub port: u16,
    /// The address to listen on. The desktop and the CLI pass `0.0.0.0`, so a phone
    /// on the same network can reach the host.
    pub bind: IpAddr,
}

/// A running server. Dropping it stops it.
pub struct RemoteServer {
    shared: Arc<Shared>,
    local_addr: SocketAddr,
}

impl RemoteServer {
    /// Loads (or creates) the identity and the devices, binds the port and starts
    /// accepting. Must run inside a Tokio runtime.
    pub async fn start(options: ServerOptions, host: Arc<dyn Host>) -> Result<RemoteServer, Error> {
        let identity = Identity::load_or_create(&options.dir)?;
        let tls = identity.server_config()?;
        let listener = TcpListener::bind(SocketAddr::new(options.bind, options.port)).await?;
        let local_addr = listener.local_addr()?;
        let shared = Arc::new(Shared::new(
            host,
            Devices::load(&options.dir),
            Pairing::new(),
            tls,
            identity.fingerprint().to_string(),
            options.bind,
        ));
        tokio::spawn(accept_loop(listener, Arc::clone(&shared)));
        tokio::spawn(revocation_watch_loop(Arc::clone(&shared)));
        Ok(Self { shared, local_addr })
    }

    /// The address the server listens on, with the port the OS chose if one was asked for.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The SHA-256 of the server's certificate, which the pairing code carries.
    pub fn fingerprint(&self) -> &str {
        &self.shared.fingerprint
    }

    /// Issues a fresh pairing code, replacing the previous one, and builds the offer
    /// that carries it.
    pub fn offer_pairing(&self) -> Result<PairingOffer, Error> {
        let (code, expires) = self.shared.pairing.issue()?;
        let uri = offer_uri(
            &code,
            &self.shared.fingerprint,
            self.local_addr.port(),
            &advertised_addresses(self.shared.bind),
            &self.shared.host.name(),
        );
        PairingOffer::new(uri, expires)
    }

    pub fn devices(&self) -> Vec<DeviceSummary> {
        self.shared.devices.list()
    }

    /// Unpairs a device and closes its open connections at once. `false` when there
    /// was no such device.
    pub fn revoke(&self, id: &DeviceId) -> Result<bool, Error> {
        let removed = self.shared.devices.revoke(id)?;
        // After the removal: a connection registers only while its device is listed,
        // so once the list lacks the device, none can be missed here.
        self.shared.cancel_device(id);
        Ok(removed)
    }

    /// Stops accepting and closes every connection.
    pub fn stop(&self) {
        self.shared.cancel.cancel();
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn normalize_peer_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

#[derive(Default)]
struct PerIpHandshakes {
    counts: Mutex<HashMap<IpAddr, usize>>,
}

struct PerIpPermit {
    table: Arc<PerIpHandshakes>,
    ip: IpAddr,
}

impl Drop for PerIpPermit {
    fn drop(&mut self) {
        let mut counts = self.table.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = counts.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

impl PerIpHandshakes {
    fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<PerIpPermit> {
        let ip = normalize_peer_ip(ip);
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        let current = counts.get(&ip).copied().unwrap_or(0);
        if current >= MAX_CONCURRENT_HANDSHAKES_PER_IP {
            return None;
        }
        counts.insert(ip, current + 1);
        Some(PerIpPermit {
            table: Arc::clone(self),
            ip,
        })
    }
}

async fn revocation_watch_loop(shared: Arc<Shared>) {
    loop {
        tokio::select! {
            () = shared.cancel.cancelled() => break,
            () = tokio::time::sleep(REVOCATION_POLL_INTERVAL) => {
                if shared.has_live_connections() {
                    let s = Arc::clone(&shared);
                    let _ = tokio::task::spawn_blocking(move || s.poll_cross_process_revocations()).await;
                }
            }
        }
    }
}

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let handshakes = Arc::new(Semaphore::new(MAX_CONCURRENT_HANDSHAKES));
    let per_ip = Arc::new(PerIpHandshakes::default());
    loop {
        tokio::select! {
            () = shared.cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((socket, peer)) => {
                    let Some(ip_permit) = per_ip.try_acquire(peer.ip()) else {
                        tracing::debug!(%peer, "per-IP concurrent handshake limit reached, dropping connection");
                        drop(socket);
                        continue;
                    };
                    let Ok(permit) = Arc::clone(&handshakes).try_acquire_owned() else {
                        tracing::debug!(%peer, "concurrent handshake limit reached, dropping connection");
                        drop(ip_permit);
                        drop(socket);
                        continue;
                    };
                    let shared_clone = Arc::clone(&shared);
                    tokio::spawn(handshake::scope_permit(
                        permit,
                        ip_permit,
                        connection::serve(socket, peer, shared_clone),
                    ));
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not accept a connection");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use futures_util::{SinkExt, StreamExt};
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpStream;
    use tokio::sync::watch;
    use tokio::time::timeout;
    use tokio_rustls::TlsConnector;
    use tokio_tungstenite::client_async;
    use tokio_tungstenite::tungstenite::Message;
    use yaca_core::event::AgentEvent;
    use yaca_core::id::SessionId;
    use yaca_core::usage::ModelInfo;
    use yaca_core::SessionMeta;

    use super::*;
    use crate::files::TestDir;
    use crate::host::LiveChat;
    use crate::protocol::{ClientMessage, ServerMessage, Startup, PROTOCOL_VERSION};
    use crate::tls::fingerprint;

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

    #[tokio::test]
    async fn handshake_semaphore_bounds_in_flight_handshakes_but_not_live_sessions() {
        let dir = TestDir::new();
        let server = RemoteServer::start(
            ServerOptions {
                dir: dir.path().to_path_buf(),
                port: 0,
                bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            },
            DummyHost::new(),
        )
        .await
        .unwrap();

        // Establish one authenticated session and keep it open; it must release
        // its handshake permit once admitted.
        let code = server
            .offer_pairing()
            .unwrap()
            .uri
            .split(['?', '&'])
            .find_map(|pair| pair.strip_prefix("code="))
            .unwrap()
            .to_string();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(PinnedCert {
            fingerprint: server.fingerprint().to_string(),
            provider: Arc::clone(&provider),
        });
        let tls_cfg = Arc::new(
            ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth(),
        );
        let tcp = TcpStream::connect(server.local_addr()).await.unwrap();
        let tls = TlsConnector::from(tls_cfg)
            .connect(ServerName::try_from("yaca.local").unwrap(), tcp)
            .await
            .unwrap();
        let (mut authed_ws, _) = client_async("wss://yaca.local/", tls).await.unwrap();
        let pair_msg = serde_json::to_string(&ClientMessage::Pair {
            code,
            device_name: "Phone".into(),
            protocol: PROTOCOL_VERSION,
        })
        .unwrap();
        authed_ws.send(Message::text(pair_msg)).await.unwrap();
        match authed_ws.next().await.unwrap().unwrap() {
            Message::Text(text) => {
                assert!(matches!(
                    serde_json::from_str::<ServerMessage>(text.as_str()).unwrap(),
                    ServerMessage::Paired { .. }
                ));
            }
            other => panic!("expected Paired, got {other:?}"),
        }

        // Fill all per-IP handshake slots from loopback; all
        // MAX_CONCURRENT_HANDSHAKES_PER_IP must be accepted (proving the live session released its slot).
        let mut idle = Vec::with_capacity(MAX_CONCURRENT_HANDSHAKES_PER_IP);
        for _ in 0..MAX_CONCURRENT_HANDSHAKES_PER_IP {
            idle.push(TcpStream::connect(server.local_addr()).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;

        // The 8th idle socket is waiting on TLS ClientHello, not closed.
        let mut buf = [0u8; 1];
        assert!(
            timeout(Duration::from_millis(50), idle[MAX_CONCURRENT_HANDSHAKES_PER_IP - 1].read(&mut buf))
                .await
                .is_err(),
            "last per-IP handshake slot should still be held open"
        );

        // One more connection beyond MAX_CONCURRENT_HANDSHAKES_PER_IP is dropped cleanly.
        let mut overflow = TcpStream::connect(server.local_addr()).await.unwrap();
        let read_res = timeout(Duration::from_secs(1), overflow.read(&mut buf))
            .await
            .expect("overflow connection should close promptly");
        assert!(matches!(read_res, Ok(0) | Err(_)));
    }
}
