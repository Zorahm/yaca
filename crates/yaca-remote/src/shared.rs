//! What every connection of one server shares: the host, the devices, the pairing
//! code, the failed-handshake counts, and the live connections that revoking a
//! device has to reach.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use rustls::ServerConfig;
use tokio_util::sync::CancellationToken;

use crate::devices::Devices;
use crate::host::Host;
use crate::limit::Limiter;
use crate::pairing::Pairing;
use crate::protocol::DeviceId;

pub(crate) struct Shared {
    pub(crate) host: Arc<dyn Host>,
    pub(crate) devices: Devices,
    pub(crate) pairing: Pairing,
    pub(crate) tls: Arc<ServerConfig>,
    pub(crate) fingerprint: String,
    pub(crate) bind: IpAddr,
    /// Every connection is a child of this token, so stopping the server stops them
    /// all at once.
    pub(crate) cancel: CancellationToken,
    pub(crate) limiter: Limiter,
    live: Mutex<LiveTable>,
    devices_stamp: Mutex<Option<(u64, u128)>>,
}

#[derive(Default)]
struct LiveTable {
    next: u64,
    connections: HashMap<u64, Live>,
}

struct Live {
    device: DeviceId,
    token: CancellationToken,
}

impl Shared {
    pub(crate) fn new(
        host: Arc<dyn Host>,
        devices: Devices,
        pairing: Pairing,
        tls: Arc<ServerConfig>,
        fingerprint: String,
        bind: IpAddr,
    ) -> Self {
        let initial_stamp = devices.stamp();
        Self {
            host,
            devices,
            pairing,
            tls,
            fingerprint,
            bind,
            cancel: CancellationToken::new(),
            limiter: Limiter::default(),
            live: Mutex::new(LiveTable::default()),
            devices_stamp: Mutex::new(initial_stamp),
        }
    }

    /// Registers a connection of `device` so that revoking the device can reach it.
    /// `None` when the device is not paired (any more).
    ///
    /// Disk I/O is always performed outside [`Shared::live`] so slow filesystem
    /// locks never stall connection registration or teardown.
    pub(crate) fn register(
        self: &Arc<Self>,
        device: &DeviceId,
        token: CancellationToken,
    ) -> Option<LiveGuard> {
        let stamp_before = self.devices.stamp();
        if !self.devices.contains(device) {
            return None;
        }
        let guard = {
            let mut table = self.table();
            let key = table.next;
            table.next += 1;
            table.connections.insert(
                key,
                Live {
                    device: device.clone(),
                    token,
                },
            );
            LiveGuard {
                shared: Arc::clone(self),
                key,
                device: device.clone(),
            }
        };
        let stamp_after = self.devices.stamp();
        if stamp_after != stamp_before && !self.devices.contains(device) {
            return None;
        }
        *self
            .devices_stamp
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = stamp_after;
        Some(guard)
    }

    pub(crate) fn has_live_connections(&self) -> bool {
        !self.table().connections.is_empty()
    }

    /// Detects revocations made on disk by another process (Desktop vs `yaca serve`)
    /// without holding `live` across filesystem I/O, cancelling revoked sockets.
    pub(crate) fn poll_cross_process_revocations(&self) {
        let stamp_now = self.devices.stamp();
        let prev = *self
            .devices_stamp
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if stamp_now == prev {
            return;
        }
        let snapshot: Vec<(DeviceId, CancellationToken)> = self
            .table()
            .connections
            .values()
            .map(|l| (l.device.clone(), l.token.clone()))
            .collect();
        if snapshot.is_empty() {
            *self
                .devices_stamp
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = stamp_now;
            return;
        }
        let listed: HashSet<String> = self
            .devices
            .list()
            .into_iter()
            .map(|d| d.id)
            .collect();
        for (device, token) in snapshot {
            if !listed.contains(&device.0) {
                token.cancel();
            }
        }
        *self
            .devices_stamp
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = self.devices.stamp();
    }

    /// Verifies that `device` is still paired when `devices.json` has changed
    /// since the last check; cancels `token` and returns `false` if revoked.
    pub(crate) fn ensure_device_active(
        &self,
        device: &DeviceId,
        token: &CancellationToken,
    ) -> bool {
        let stamp_now = self.devices.stamp();
        let prev = *self
            .devices_stamp
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if stamp_now != prev {
            self.poll_cross_process_revocations();
            if !self.devices.contains(device) {
                token.cancel();
                return false;
            }
        }
        !token.is_cancelled()
    }

    /// Closes every live connection of `device`. The device must already be gone
    /// from [`Devices`], or a connection that registers in between would live on.
    pub(crate) fn cancel_device(&self, device: &DeviceId) {
        for live in self.table().connections.values() {
            if live.device == *device {
                live.token.cancel();
            }
        }
    }

    fn table(&self) -> MutexGuard<'_, LiveTable> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A registered connection. Dropping it unregisters the connection.
pub(crate) struct LiveGuard {
    shared: Arc<Shared>,
    key: u64,
    pub(crate) device: DeviceId,
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        self.shared.table().connections.remove(&self.key);
    }
}
