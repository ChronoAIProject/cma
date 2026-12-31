use crate::request_rules::{rate_entry, rate_window_live};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex, time::Instant};

#[derive(Default)]
pub(super) struct RateLimit(Mutex<HashMap<[u8; 32], (Instant, u16)>>);

impl RateLimit {
    // formal: no decision — Read the monotonic clock once and pass the exact capability to admit_at.
    pub(super) fn charge(&self, capability: &str) -> bool {
        self.admit_at(capability, Instant::now())
    }

    // formal: core — SHA-256 selects the capability window under a mutex. The clock supplies elapsed time to rate_window_live and rate_entry selects the exact retained start and next count. | request_rules::rate_entry
    fn admit_at(&self, capability: &str, now: Instant) -> bool {
        let digest: [u8; 32] = Sha256::digest(capability.as_bytes()).into();
        let Ok(mut windows) = self.0.lock() else {
            return false;
        };
        windows.retain(|_, (started, _)| {
            rate_window_live(now.saturating_duration_since(*started).as_nanos())
        });
        let previous = windows.get(&digest).copied();
        let Some(next) = rate_entry(windows.len(), previous, now) else {
            return false;
        };
        windows.insert(digest, next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WINDOW: Duration = Duration::from_secs(60);
    const REQUESTS: u16 = 60;
    const IDENTITIES: usize = 1024;

    #[test]
    fn limits_are_bounded_per_identity_and_recover_after_window() {
        let limiter = RateLimit::default();
        let now = Instant::now();
        for _ in 0..REQUESTS {
            assert!(limiter.admit_at("identity-a", now));
        }
        assert!(!limiter.admit_at("identity-a", now));
        assert!(limiter.admit_at("identity-b", now));
        assert!(limiter.admit_at("identity-a", now + WINDOW));
        for index in 0..IDENTITIES - 1 {
            assert!(limiter.admit_at(&index.to_string(), now + WINDOW));
        }
        assert!(!limiter.admit_at("overflow", now + WINDOW));
        assert_eq!(limiter.0.lock().unwrap().len(), IDENTITIES);
    }
}
