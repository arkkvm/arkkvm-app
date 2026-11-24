//! Resolve `.local` hostnames via the shared mdns-sd daemon and rewrite ICE candidate addresses.
//!
//! webrtc/rtc MulticastDnsMode is Disabled (avoids demux misclassification on 5353);
//! remote mDNS candidates are rewritten to concrete IPs before set_remote_description /
//! add_ice_candidate.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mdns_sd::{HostnameResolutionEvent, ScopedIp, ServiceDaemon};
use tracing::{debug, warn};

/// mdns-sd resolve_hostname timeout (milliseconds).
const RESOLVE_TIMEOUT_MS: u64 = 800;
/// Positive resolve cache TTL.
const CACHE_TTL: Duration = Duration::from_secs(45);

lazy_static::lazy_static! {
    static ref RESOLVE_CACHE: Mutex<HashMap<String, CacheEntry>> = Mutex::new(HashMap::new());
}

#[derive(Clone, Debug)]
struct CacheEntry {
    ip: IpAddr,
    expires_at: Instant,
}

/// Normalize a hostname so mdns-sd `check_hostname` accepts it (must end with `.local.`).
pub fn normalize_mdns_hostname(name: &str) -> String {
    let mut s = name.trim().to_string();
    while s.ends_with('.') {
        s.pop();
    }
    let lower = s.to_ascii_lowercase();
    if lower.ends_with(".local") {
        format!("{s}.")
    } else {
        format!("{s}.local.")
    }
}

fn cache_key(name: &str) -> String {
    normalize_mdns_hostname(name).to_ascii_lowercase()
}

/// True when the ICE connection-address looks like an mDNS hostname.
pub fn is_mdns_address(addr: &str) -> bool {
    let trimmed = addr.trim().trim_end_matches('.');
    trimmed.to_ascii_lowercase().ends_with(".local")
}

/// fe80::/10 — avoid unstable `Ipv6Addr::is_unicast_link_local`.
fn is_ipv6_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

/// fc00::/7 unique local.
fn is_ipv6_unique_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

/// Conservative "global" check without unstable `is_unicast_global`.
fn is_ipv6_global(ip: Ipv6Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_multicast()
        && !is_ipv6_link_local(ip)
        && !is_ipv6_unique_local(ip)
}

/// Preference rank (lower is better). Loopback should be filtered out first.
///
/// 1. IPv4 global/private
/// 2. IPv6 global
/// 3. other non-link-local IPv6 (e.g. ULA)
/// 4. IPv4 link-local
/// 5. IPv6 link-local
pub fn ip_preference_rank(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if v4.is_link_local() => 4,
        IpAddr::V4(_) => 0,
        IpAddr::V6(v6) if is_ipv6_link_local(v6) => 5,
        IpAddr::V6(v6) if is_ipv6_global(v6) => 1,
        IpAddr::V6(_) => 2,
    }
}

/// Pick one address from a set using the plan preference order. Skips loopback.
pub fn pick_preferred_ip(addrs: impl IntoIterator<Item = IpAddr>) -> Option<IpAddr> {
    addrs
        .into_iter()
        .filter(|ip| !ip.is_loopback())
        .min_by_key(|ip| ip_preference_rank(*ip))
}

pub fn pick_preferred_scoped_ip(addrs: impl IntoIterator<Item = ScopedIp>) -> Option<IpAddr> {
    pick_preferred_ip(addrs.into_iter().map(|a| a.to_ip_addr()))
}

/// Extract the connection-address field (5th token) from an ICE candidate attribute.
pub fn extract_candidate_address(candidate: &str) -> Option<&str> {
    let body = candidate
        .strip_prefix("a=candidate:")
        .or_else(|| candidate.strip_prefix("candidate:"))?;
    body.split_whitespace().nth(4)
}

/// Replace the connection-address field; preserves `a=` / `candidate:` prefix.
pub fn rewrite_candidate_address_field(candidate: &str, new_addr: &str) -> Option<String> {
    let (prefix, body) = if let Some(rest) = candidate.strip_prefix("a=candidate:") {
        ("a=candidate:", rest)
    } else if let Some(rest) = candidate.strip_prefix("candidate:") {
        ("candidate:", rest)
    } else {
        return None;
    };

    let mut parts: Vec<String> = body.split_whitespace().map(|s| s.to_string()).collect();
    if parts.len() < 6 {
        return None;
    }
    parts[4] = new_addr.to_string();
    Some(format!("{prefix}{}", parts.join(" ")))
}

fn cache_get(key: &str) -> Option<IpAddr> {
    let mut guard = RESOLVE_CACHE.lock().ok()?;
    let entry = guard.get(key)?;
    if Instant::now() >= entry.expires_at {
        guard.remove(key);
        return None;
    }
    Some(entry.ip)
}

fn cache_put(key: String, ip: IpAddr) {
    if let Ok(mut guard) = RESOLVE_CACHE.lock() {
        guard.insert(
            key,
            CacheEntry {
                ip,
                expires_at: Instant::now() + CACHE_TTL,
            },
        );
    }
}

#[cfg(test)]
pub fn clear_resolve_cache_for_test() {
    if let Ok(mut guard) = RESOLVE_CACHE.lock() {
        guard.clear();
    }
}

#[cfg(test)]
pub fn cache_put_for_test(name: &str, ip: IpAddr) {
    cache_put(cache_key(name), ip);
}

/// Resolve a `.local` hostname via mdns-sd. Returns `None` on timeout / failure.
pub async fn resolve_hostname_with_daemon(
    daemon: &ServiceDaemon,
    hostname: &str,
) -> Option<IpAddr> {
    let key = cache_key(hostname);
    if let Some(ip) = cache_get(&key) {
        debug!(hostname, %ip, "mDNS resolve cache hit");
        return Some(ip);
    }

    let normalized = normalize_mdns_hostname(hostname);
    let receiver = match daemon.resolve_hostname(&normalized, Some(RESOLVE_TIMEOUT_MS)) {
        Ok(r) => r,
        Err(e) => {
            warn!(hostname = %normalized, error = %e, "mDNS resolve_hostname failed to start");
            return None;
        }
    };

    loop {
        match receiver.recv_async().await {
            Ok(HostnameResolutionEvent::AddressesFound(_name, addrs)) => {
                let Some(ip) = pick_preferred_scoped_ip(addrs) else {
                    warn!(hostname = %normalized, "mDNS AddressesFound with no usable IP");
                    continue;
                };
                cache_put(key, ip);
                debug!(hostname = %normalized, %ip, "mDNS hostname resolved");
                let _ = daemon.stop_resolve_hostname(&normalized);
                return Some(ip);
            }
            Ok(HostnameResolutionEvent::SearchTimeout(_))
            | Ok(HostnameResolutionEvent::SearchStopped(_)) => {
                debug!(hostname = %normalized, "mDNS hostname resolve timed out / stopped");
                return None;
            }
            Ok(HostnameResolutionEvent::SearchStarted(_))
            | Ok(HostnameResolutionEvent::AddressesRemoved(_, _)) => {}
            Ok(_) => {}
            Err(e) => {
                warn!(hostname = %normalized, error = %e, "mDNS resolve channel closed");
                return None;
            }
        }
    }
}

/// Resolve using the process-wide mDNS daemon, if initialized.
pub async fn resolve_local_host(hostname: &str) -> Option<IpAddr> {
    let mdns = super::MDNS.get()?;
    let daemon = mdns.daemon_handle().await?;
    resolve_hostname_with_daemon(&daemon, hostname).await
}

/// Collect unique mDNS hostnames from SDP `a=candidate:` lines (original address spellings).
pub fn collect_mdns_hostnames_from_sdp(sdp: &str) -> Vec<String> {
    let mut seen = HashMap::<String, String>::new();
    for line in sdp.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("a=candidate:") && !trimmed.starts_with("candidate:") {
            continue;
        }
        let Some(addr) = extract_candidate_address(trimmed) else {
            continue;
        };
        if !is_mdns_address(addr) {
            continue;
        }
        seen.entry(cache_key(addr)).or_insert_with(|| addr.to_string());
    }
    seen.into_values().collect()
}

/// Rewrite SDP candidate lines using a pre-resolved map keyed by [`cache_key`].
/// Unresolved `.local` candidate lines are dropped.
pub fn rewrite_sdp_with_resolved(sdp: &str, resolved: &HashMap<String, IpAddr>) -> String {
    let mut out = String::with_capacity(sdp.len());
    let ends_with_newline = sdp.ends_with('\n');

    for (idx, line) in sdp.lines().enumerate() {
        let trimmed = line.trim();
        let is_candidate =
            trimmed.starts_with("a=candidate:") || trimmed.starts_with("candidate:");

        if is_candidate {
            match extract_candidate_address(trimmed) {
                Some(addr) if is_mdns_address(addr) => {
                    match resolved.get(&cache_key(addr)) {
                        Some(ip) => {
                            let rewritten = rewrite_candidate_address_field(trimmed, &ip.to_string())
                                .unwrap_or_else(|| trimmed.to_string());
                            if idx > 0 {
                                out.push('\n');
                            }
                            out.push_str(&rewritten);
                        }
                        None => {
                            debug!(candidate = trimmed, "dropping unresolved .local ICE candidate");
                            // skip line
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }

        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }

    if ends_with_newline && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Resolve all unique `.local` hostnames in SDP (once each) and rewrite addresses.
pub async fn rewrite_sdp_mdns_addresses(sdp: &str) -> String {
    let hostnames = collect_mdns_hostnames_from_sdp(sdp);
    if hostnames.is_empty() {
        return sdp.to_string();
    }

    let mut resolved = HashMap::new();
    for host in hostnames {
        if let Some(ip) = resolve_local_host(&host).await {
            resolved.insert(cache_key(&host), ip);
        } else {
            warn!(hostname = %host, "failed to resolve .local ICE candidate hostname");
        }
    }
    rewrite_sdp_with_resolved(sdp, &resolved)
}

/// Rewrite a trickle ICE candidate string. Returns `None` if a `.local` address
/// could not be resolved (caller should skip adding the candidate).
pub async fn rewrite_ice_candidate_string(candidate: &str) -> Option<String> {
    let addr = match extract_candidate_address(candidate) {
        Some(a) => a,
        None => return Some(candidate.to_string()),
    };
    if !is_mdns_address(addr) {
        return Some(candidate.to_string());
    }
    let ip = resolve_local_host(addr).await?;
    rewrite_candidate_address_field(candidate, &ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn normalize_appends_trailing_dot() {
        assert_eq!(normalize_mdns_hostname("foo.local"), "foo.local.");
        assert_eq!(normalize_mdns_hostname("foo.local."), "foo.local.");
        assert_eq!(normalize_mdns_hostname("Foo.Local"), "Foo.Local.");
    }

    #[test]
    fn detects_mdns_address() {
        assert!(is_mdns_address("abc.local"));
        assert!(is_mdns_address("abc.local."));
        assert!(is_mdns_address("ABC.LOCAL"));
        assert!(!is_mdns_address("192.168.1.1"));
        assert!(!is_mdns_address("example.com"));
    }

    #[test]
    fn prefers_ipv4_over_ipv6_and_link_local() {
        let v4: IpAddr = Ipv4Addr::new(192, 168, 1, 10).into();
        let v6: IpAddr = Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 0x1111).into();
        let ll4: IpAddr = Ipv4Addr::new(169, 254, 1, 1).into();
        let ll6: IpAddr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1).into();
        let loopback: IpAddr = Ipv4Addr::LOCALHOST.into();

        assert_eq!(
            pick_preferred_ip([v6, ll4, v4, ll6, loopback]),
            Some(v4)
        );
        assert_eq!(pick_preferred_ip([ll6, v6, ll4]), Some(v6));
        assert_eq!(pick_preferred_ip([ll6, ll4]), Some(ll4));
        assert_eq!(pick_preferred_ip([loopback]), None);
    }

    #[test]
    fn rewrite_candidate_address_keeps_prefix() {
        let c = "candidate:1 1 udp 2122260223 host-abc.local 54321 typ host generation 0";
        let out = rewrite_candidate_address_field(c, "192.168.1.5").unwrap();
        assert_eq!(
            out,
            "candidate:1 1 udp 2122260223 192.168.1.5 54321 typ host generation 0"
        );

        let a = "a=candidate:1 1 udp 2122260223 host-abc.local. 54321 typ host";
        let out = rewrite_candidate_address_field(a, "10.0.0.2").unwrap();
        assert_eq!(
            out,
            "a=candidate:1 1 udp 2122260223 10.0.0.2 54321 typ host"
        );
        assert_eq!(extract_candidate_address(c), Some("host-abc.local"));
    }

    #[test]
    fn rewrite_sdp_replaces_and_drops() {
        let sdp = "\
v=0
a=candidate:1 1 udp 1 host.local 1111 typ host
a=candidate:2 1 udp 1 192.168.1.2 2222 typ host
a=candidate:3 1 udp 1 other.local 3333 typ host
a=ice-ufrag:test
";
        let mut resolved = HashMap::new();
        resolved.insert(
            cache_key("host.local"),
            IpAddr::V4(Ipv4Addr::new(192, 168, 12, 50)),
        );
        // other.local intentionally unresolved → dropped

        let out = rewrite_sdp_with_resolved(sdp, &resolved);
        assert!(out.contains("a=candidate:1 1 udp 1 192.168.12.50 1111 typ host"));
        assert!(out.contains("a=candidate:2 1 udp 1 192.168.1.2 2222 typ host"));
        assert!(!out.contains("other.local"));
        assert!(out.contains("a=ice-ufrag:test"));
        assert!(!out.contains("host.local"));
    }

    #[test]
    fn collect_hostnames_dedups() {
        let sdp = "\
a=candidate:1 1 udp 1 same.local 1 typ host
a=candidate:2 1 udp 1 same.local. 2 typ host
a=candidate:3 1 udp 1 1.2.3.4 3 typ host
";
        let hosts = collect_mdns_hostnames_from_sdp(sdp);
        assert_eq!(hosts.len(), 1);
        assert!(is_mdns_address(&hosts[0]));
    }

    #[test]
    fn cache_hit_and_expiry_key() {
        clear_resolve_cache_for_test();
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 9));
        cache_put_for_test("Same.Local", ip);
        assert_eq!(cache_get(&cache_key("same.local.")), Some(ip));
        clear_resolve_cache_for_test();
        assert_eq!(cache_get(&cache_key("same.local.")), None);
    }
}
