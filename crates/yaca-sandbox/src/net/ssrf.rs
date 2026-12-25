//! SSRF and DNS-rebinding protection executed on the host before opening any socket.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::error::{Result, SandboxError};

/// Returns `true` for loopback, RFC1918, link-local, metadata, unspecified,
/// CGNAT, multicast, reserved, and IPv4-mapped versions of those ranges.
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => is_forbidden_v6(v6),
    }
}

fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 0.0.0.0/8 (unspecified / "this network")
    o[0] == 0
        // 10.0.0.0/8 (RFC1918)
        || o[0] == 10
        // 100.64.0.0/10 (CGNAT)
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        // 127.0.0.0/8 (loopback)
        || o[0] == 127
        // 169.254.0.0/16 (link-local & cloud metadata 169.254.169.254)
        || (o[0] == 169 && o[1] == 254)
        // 172.16.0.0/12 (RFC1918)
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        // 192.168.0.0/16 (RFC1918)
        || (o[0] == 192 && o[1] == 168)
        // 224.0.0.0/4 (multicast) & 240.0.0.0/4 (reserved)
        || o[0] >= 224
}

fn is_forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_forbidden_v4(mapped);
    }
    let seg = ip.segments();
    // :: (unspecified) or ::1 (loopback)
    ip.is_unspecified()
        || ip.is_loopback()
        // fc00::/7 (unique local)
        || (seg[0] & 0xfe00) == 0xfc00
        // fe80::/10 (link-local)
        || (seg[0] & 0xffc0) == 0xfe80
        // ff00::/8 (multicast)
        || (seg[0] & 0xff00) == 0xff00
}

/// Resolves `(host, port)` strictly on the host and rejects the entire lookup
/// if ANY returned address falls inside a forbidden IP range (prevents DNS rebinding).
pub async fn resolve_and_validate(host: &str, port: u16) -> Result<SocketAddr> {
    let trimmed = host.trim().trim_matches(|c| c == '[' || c == ']');
    if let Ok(literal) = trimmed.parse::<IpAddr>() {
        if is_forbidden_ip(literal) {
            return Err(SandboxError::PolicyDenied(format!(
                "blocked forbidden IP literal {literal}"
            )));
        }
        return Ok(SocketAddr::new(literal, port));
    }

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((trimmed, port))
        .await
        .map_err(|e| SandboxError::Proxy(format!("DNS lookup failed for {trimmed}: {e}")))?
        .collect();

    if addrs.is_empty() {
        return Err(SandboxError::Proxy(format!(
            "DNS lookup returned no addresses for {trimmed}"
        )));
    }

    // Reject if ANY resolved address is private/loopback/metadata (rebinding defense).
    for addr in &addrs {
        if is_forbidden_ip(addr.ip()) {
            return Err(SandboxError::PolicyDenied(format!(
                "blocked DNS resolution to private/reserved IP for {trimmed}"
            )));
        }
    }

    Ok(addrs[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_all_spec_ssrf_ranges() {
        let blocked = [
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.5",
        ];
        for raw in blocked {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(is_forbidden_ip(ip), "expected {raw} to be blocked");
        }

        let allowed = ["1.1.1.1", "8.8.8.8", "172.32.0.1", "2606:4700:4700::1111"];
        for raw in allowed {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(!is_forbidden_ip(ip), "expected {raw} to be allowed");
        }
    }
}
