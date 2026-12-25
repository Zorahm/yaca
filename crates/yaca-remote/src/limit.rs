//! Failed handshakes per address: the brake on guessing pairing codes and device
//! tokens.
//!
//! A code is 128 bits and a token 256, so a guesser cannot win on the numbers
//! alone. The brake is for scripts that run at full speed against the port and
//! for a phone that keeps retrying a stale token. It counts per address rather
//! than per device, because a guesser does not know a device id to aim at.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How far back a failure still counts.
pub(crate) const WINDOW: Duration = Duration::from_secs(60);
/// Failures within [`WINDOW`] that turn an address away. Five leaves room for a
/// phone whose stored token went stale and was paired again by mistake.
pub(crate) const MAX_FAILURES: usize = 5;

/// Maximum distinct IPs tracked concurrently so an attacker cannot grow
/// the rate-limiter map without bound.
const MAX_TRACKED_IPS: usize = 4096;

#[derive(Default)]
pub(crate) struct Limiter {
    state: Mutex<LimiterState>,
}

#[derive(Default)]
struct LimiterState {
    failures: HashMap<IpAddr, Vec<Instant>>,
    inflight: HashMap<IpAddr, usize>,
}

pub(crate) struct VerifyTicket<'a> {
    limiter: &'a Limiter,
    addr: IpAddr,
}

impl Drop for VerifyTicket<'_> {
    fn drop(&mut self) {
        let mut state = self.limiter.lock();
        if let Some(count) = state.inflight.get_mut(&self.addr) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.inflight.remove(&self.addr);
            }
        }
    }
}

fn normalize(addr: IpAddr) -> IpAddr {
    match addr {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

impl Limiter {
    /// Whether `addr` has used up its failures. Asked before anything is read from
    /// the socket, so a blocked address costs one refusal and no parsing.
    pub(crate) fn blocked(&self, addr: IpAddr, now: Instant) -> bool {
        let addr = normalize(addr);
        let mut state = self.lock();
        prune(&mut state.failures, now);
        state
            .failures
            .get(&addr)
            .is_some_and(|recent| recent.len() >= MAX_FAILURES)
    }

    /// Reserves an in-flight credential-verification slot for `addr`, ensuring
    /// concurrent handshakes from one IP cannot multiply `MAX_FAILURES` tries.
    pub(crate) fn try_begin_verify(&self, addr: IpAddr, now: Instant) -> Option<VerifyTicket<'_>> {
        let addr = normalize(addr);
        let mut state = self.lock();
        prune(&mut state.failures, now);
        let recorded = state.failures.get(&addr).map_or(0, Vec::len);
        let inflight = state.inflight.get(&addr).copied().unwrap_or(0);
        if recorded.saturating_add(inflight) >= MAX_FAILURES {
            return None;
        }
        *state.inflight.entry(addr).or_default() += 1;
        Some(VerifyTicket {
            limiter: self,
            addr,
        })
    }

    pub(crate) fn record(&self, addr: IpAddr, now: Instant) {
        let addr = normalize(addr);
        let mut state = self.lock();
        prune(&mut state.failures, now);
        if !state.failures.contains_key(&addr) && state.failures.len() >= MAX_TRACKED_IPS {
            if let Some(oldest) = state
                .failures
                .iter()
                .min_by_key(|(_, times)| times.last().copied().unwrap_or(now))
                .map(|(ip, _)| *ip)
            {
                state.failures.remove(&oldest);
            }
        }
        state.failures.entry(addr).or_default().push(now);
    }

    fn lock(&self) -> MutexGuard<'_, LimiterState> {
        // The map is only ever pushed to and pruned, so a panic while holding the
        // lock cannot leave it in a state that misreads an address.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Drops failures older than the window and addresses with none left, so the map
/// holds only what still counts.
fn prune(failures: &mut HashMap<IpAddr, Vec<Instant>>, now: Instant) {
    failures.retain(|_, recent| {
        recent.retain(|at| now.saturating_duration_since(*at) < WINDOW);
        !recent.is_empty()
    });
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn addr() -> IpAddr {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    }

    #[test]
    fn blocked_at_the_max_failure_and_not_before() {
        let limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..MAX_FAILURES - 1 {
            limiter.record(addr(), now);
        }
        assert!(!limiter.blocked(addr(), now));
        limiter.record(addr(), now);
        assert!(limiter.blocked(addr(), now));
    }

    #[test]
    fn other_addresses_are_not_affected() {
        let limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..MAX_FAILURES {
            limiter.record(addr(), now);
        }
        assert!(!limiter.blocked(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)), now));
    }

    #[test]
    fn failures_age_out_of_the_window() {
        let limiter = Limiter::default();
        let start = Instant::now();
        for _ in 0..MAX_FAILURES {
            limiter.record(addr(), start);
        }
        assert!(limiter.blocked(addr(), start));
        assert!(!limiter.blocked(addr(), start + WINDOW));
    }
}
