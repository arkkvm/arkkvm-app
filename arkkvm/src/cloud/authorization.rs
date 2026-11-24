//! Cloud authorization leases use monotonic deadlines after validating server expiry.
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MAX_LEASE_MS: u64 = 30_000;

pub fn deadline_at(expires_at_ms: u64, now_ms: u64, now: Instant) -> Option<Instant> {
    let remaining = expires_at_ms.checked_sub(now_ms)?;
    if remaining == 0 || remaining > MAX_LEASE_MS {
        return None;
    }
    now.checked_add(Duration::from_millis(remaining))
}

/// Estimate cloud time from a TLS-authenticated handshake and monotonic elapsed time.
/// Anchor at handshake start, conservatively counting network latency against the lease.
pub fn anchored_deadline(
    expiry: u64,
    server_ms: u64,
    anchor: Instant,
    now: Instant,
) -> Option<Instant> {
    let elapsed = u64::try_from(now.checked_duration_since(anchor)?.as_millis()).ok()?;
    deadline_at(expiry, server_ms.checked_add(elapsed)?, now)
}

#[derive(Default)]
pub struct AuthorizationLeases {
    leases: HashMap<String, Instant>,
}

impl AuthorizationLeases {
    pub fn grant(&mut self, client_id: &str, deadline: Instant) {
        self.leases.insert(client_id.to_owned(), deadline);
    }
    pub fn renew(&mut self, client_id: &str, deadline: Instant, now: Instant) -> bool {
        let Some(current) = self.leases.get_mut(client_id) else {
            return false;
        };
        // Expired/revoked authorization cannot be resurrected by a delayed renewal.
        if *current <= now {
            return false;
        }
        *current = deadline;
        true
    }
    pub fn valid(&self, client_id: &str, now: Instant) -> bool {
        self.leases.get(client_id).is_some_and(|expiry| *expiry > now)
    }
    pub fn revoke(&mut self, client_id: &str) {
        self.leases.remove(client_id);
    }
    pub fn clear(&mut self) {
        self.leases.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cloud_anchor_uses_only_monotonic_elapsed_and_rejects_delayed_frames() {
        let anchor = Instant::now();
        // Neither device wall time nor subsequent NTP changes participate.
        let now = anchor + Duration::from_secs(5);
        assert_eq!(
            anchored_deadline(1_020_000, 1_000_000, anchor, now),
            Some(anchor + Duration::from_secs(20))
        );
        assert!(
            anchored_deadline(1_020_000, 1_000_000, anchor, anchor + Duration::from_secs(20))
                .is_none()
        );
        assert!(anchored_deadline(1_040_000, 1_000_000, anchor, now).is_none());
    }
    #[test]
    fn reject_missing_expired_and_unbounded_leases() {
        let now = Instant::now();
        assert!(deadline_at(0, 100, now).is_none());
        assert!(deadline_at(100, 100, now).is_none());
        assert!(deadline_at(30_101, 100, now).is_none());
        assert_eq!(deadline_at(30_100, 100, now), Some(now + Duration::from_secs(30)));
    }
    #[test]
    fn revocation_and_expiry_cannot_be_renewed_or_affect_other_clients() {
        let now = Instant::now();
        let end = now + Duration::from_secs(10);
        let mut leases = AuthorizationLeases::default();
        leases.grant("browser", end);
        leases.grant("agent", end);
        leases.revoke("browser");
        assert!(!leases.renew("browser", end, now));
        assert!(leases.valid("agent", now));
        assert!(!leases.renew("agent", end + Duration::from_secs(30), end));
        assert!(!leases.valid("agent", end));
        leases.clear();
        assert!(!leases.valid("agent", now));
    }
}
