//! Wire protocol between the unprivileged Yaca host and the `yaca-net-broker`
//! Windows service (`\\.\pipe\yaca-net-broker`).

use serde::{Deserialize, Serialize};

/// Fixed Named Pipe endpoint exposed by `yaca-net-broker`.
pub const NET_BROKER_PIPE: &str = r"\\.\pipe\yaca-net-broker";

/// Windows Service name installed by the NSIS installer.
pub const NET_BROKER_SERVICE_NAME: &str = "YacaNetBroker";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BrokerRequest {
    Ping,
    OpenLoopback {
        app_container_sid: String,
        port: u16,
    },
    CloseFilter {
        lease_id: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BrokerResponse {
    Pong { version: String },
    Opened { lease_id: u64 },
    Closed,
    Error { message: String },
}
