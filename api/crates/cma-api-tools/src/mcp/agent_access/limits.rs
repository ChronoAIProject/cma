use crate::request_rules::{rate_admission, rate_window_live};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::Instant,
};

#[derive(Default)]
pub(super) struct RateLimit(Mutex<HashMap<[u8; 32], (Instant, u16)>>);

impl RateLimit {
    pub(super) fn admit(&self, capability: &str) -> bool {
        self.admit_at(capability, Instant::now())
    }

    fn admit_at(&self, capability: &str, now: Instant) -> bool {
        let digest: [u8; 32] = Sha256::digest(capability.as_bytes()).into();
        let Ok(mut windows) = self.0.lock() else {
            return false;
        };
        windows.retain(|_, (started, _)| {
            rate_window_live(now.saturating_duration_since(*started).as_nanos())
        });
        let used = windows.get(&digest).map(|&(_, used)| used);
        let Some(next) = rate_admission(windows.len(), used) else {
            return false;
        };
        windows.entry(digest).or_insert((now, 0)).1 = next;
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
