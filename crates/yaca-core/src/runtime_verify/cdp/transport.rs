//! Minimal native Rust Chrome DevTools Protocol (CDP) WebSocket client built on
//! `tokio-tungstenite` and `serde_json`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::error::CoreError;

#[derive(Debug, Clone)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
}

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

#[derive(Clone)]
pub struct CdpTransport {
    tx: mpsc::Sender<String>,
    pending: PendingMap,
    events: broadcast::Sender<CdpEvent>,
    next_id: Arc<AtomicU64>,
}

impl CdpTransport {
    /// Connects to a page target's `webSocketDebuggerUrl`.
    pub async fn connect(ws_url: &str) -> Result<Self, CoreError> {
        let (ws_stream, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|e| CoreError::Config(format!("CDP WebSocket connect failed: {e}")))?;

        let (mut writer, mut reader) = ws_stream.split();
        let (tx, mut rx) = mpsc::channel::<String>(256);
        let (events, _) = broadcast::channel::<CdpEvent>(1_024);
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));

        let write_task = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if writer.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });

        let pending_read = pending.clone();
        let events_read = events.clone();
        tokio::spawn(async move {
            while let Some(frame) = reader.next().await {
                let Ok(msg) = frame else { break };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                let Ok(val) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
                    let sender = pending_read
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                    if let Some(tx) = sender {
                        if let Some(err) = val.get("error") {
                            let msg = err
                                .get("message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("CDP error")
                                .to_string();
                            let _ = tx.send(Err(msg));
                        } else {
                            let _ = tx.send(Ok(val.get("result").cloned().unwrap_or(Value::Null)));
                        }
                    }
                } else if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
                    let params = val.get("params").cloned().unwrap_or(Value::Null);
                    let _ = events_read.send(CdpEvent {
                        method: method.to_string(),
                        params,
                    });
                }
            }
            write_task.abort();
            let mut map = pending_read.lock().unwrap_or_else(|e| e.into_inner());
            for (_, tx) in map.drain() {
                let _ = tx.send(Err("CDP connection closed".into()));
            }
        });

        Ok(CdpTransport {
            tx,
            pending,
            events,
            next_id: Arc::new(AtomicU64::new(1)),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.events.subscribe()
    }

    /// Sends a CDP command and waits for its response within `timeout`.
    pub async fn send(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CoreError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, resp_tx);

        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();

        if self.tx.send(payload).await.is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(CoreError::Config(format!(
                "CDP transport closed before sending {method}"
            )));
        }

        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(msg))) => Err(CoreError::Config(format!("CDP {method} failed: {msg}"))),
            Ok(Err(_)) => Err(CoreError::Config(format!(
                "CDP {method} response channel dropped"
            ))),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err(CoreError::Config(format!(
                    "CDP {method} timed out after {}ms",
                    timeout.as_millis()
                )))
            }
        }
    }

    /// Fire-and-forget command helper (e.g. `Page.screencastFrameAck`).
    pub fn send_noreply(&self, method: &str, params: Value) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();
        let _ = self.tx.try_send(payload);
    }
}

/// Discovers the first `"page"` target WebSocket URL from Chrome's local
/// `/json/list` HTTP debugging endpoint.
pub async fn discover_page_ws_url(debug_port: u16) -> Result<String, CoreError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| CoreError::Config(e.to_string()))?;

    let url = format!("http://127.0.0.1:{debug_port}/json/list");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(resp) = client.get(&url).send().await {
            if let Ok(targets) = resp.json::<Value>().await {
                if let Some(ws) = targets
                    .as_array()
                    .and_then(|arr| {
                        arr.iter()
                            .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                            .or_else(|| arr.first())
                    })
                    .and_then(|t| t.get("webSocketDebuggerUrl"))
                    .and_then(|u| u.as_str())
                {
                    return Ok(ws.to_string());
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(CoreError::Config(format!(
                "timed out waiting for CDP page target on port {debug_port}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}
