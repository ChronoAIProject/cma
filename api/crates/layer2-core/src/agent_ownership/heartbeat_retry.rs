use super::{OwnershipError, HEARTBEAT_INTERVAL_MS, STORE_DEADLINE_MS};
use std::time::Duration;
use tokio::time::Instant;

// Reserve time for both the MongoDB command and its response margin.
pub(super) const FINAL_HEARTBEAT_WINDOW: Duration = Duration::from_millis(500);
const FIRST_RETRY_SPACING: Duration = Duration::from_millis(250);
// A batch and the next heartbeat run serially. Leave two usable attempts
// plus their spacing so a late timer wake cannot force the final latch.
pub(super) const HEARTBEAT_RETRY_BUDGET: Duration = FINAL_HEARTBEAT_WINDOW
    .saturating_mul(2)
    .saturating_add(FIRST_RETRY_SPACING);

pub(super) struct RetryState {
    generation: u64,
    pub episode: Option<Episode>,
    pub next_at: Instant,
}

pub(super) struct Episode {
    generation: u64,
    pub started: Instant,
    pub confirmed_until: Instant,
    pub failures: u32,
    final_attempted: bool,
}

/// Only a coordinator episode that observed a typed transient failure mints this.
#[derive(Clone, Copy)]
pub(super) struct TransientEpisode {
    generation: u64,
}

impl TransientEpisode {
    pub(super) fn matches(self, generation: u64) -> bool {
        self.generation == generation
    }
}

impl Episode {
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn proof(&self) -> Option<TransientEpisode> {
        (self.failures > 0).then_some(TransientEpisode {
            generation: self.generation,
        })
    }

    pub(super) fn attempt_until(&mut self, now: Instant) -> Option<Instant> {
        if self.final_attempted || now >= self.confirmed_until {
            return None;
        }
        let full = now + Duration::from_millis(STORE_DEADLINE_MS);
        // Cancelling a write can hold the permit until its session is settled.
        // Leave up to one tick for cleanup and confirmation, splitting short
        // leases only while two usable attempts still fit.
        let remaining = self.confirmed_until - now;
        if self.failures == 0 && remaining >= 2 * FINAL_HEARTBEAT_WINDOW {
            let reserve = (remaining / 2).min(Duration::from_millis(HEARTBEAT_INTERVAL_MS));
            return Some(full.min(self.confirmed_until - reserve));
        }
        // Keep the whole call budget, but a quick refusal can still leave a
        // spaced retry. Latch only when such a retry can no longer fit.
        if remaining < self.next_spacing() + FINAL_HEARTBEAT_WINDOW {
            self.final_attempted = true;
        }
        Some(full.min(self.confirmed_until))
    }

    fn next_spacing(&self) -> Duration {
        match self.failures {
            0 => FIRST_RETRY_SPACING,
            1 => Duration::from_millis(500),
            _ => Duration::from_millis(1_000),
        }
    }

    pub(super) fn unavailable(&mut self, now: Instant) -> Instant {
        let spacing = self.next_spacing();
        self.failures = self.failures.saturating_add(1);
        if self.final_attempted {
            return self.confirmed_until;
        }
        let final_window = self.confirmed_until - FINAL_HEARTBEAT_WINDOW;
        // Count a slow first call toward the spacing when only the final
        // attempt fits. It stays latched and bounded by the old lease.
        let from = if self.failures == 1
            && now + Duration::from_millis(STORE_DEADLINE_MS) > self.confirmed_until
        {
            self.started
        } else {
            now
        };
        (from + spacing).min(final_window).max(now)
    }
}

impl RetryState {
    pub(super) fn new() -> Self {
        Self {
            generation: 0,
            episode: None,
            next_at: Instant::now(),
        }
    }

    pub(super) fn begin(
        &mut self,
        confirmed_until: Instant,
    ) -> Result<&mut Episode, OwnershipError> {
        if self.episode.is_none() {
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or_else(|| OwnershipError::Invalid("heartbeat episode exhausted".into()))?;
            self.episode = Some(Episode {
                generation: self.generation,
                started: Instant::now(),
                confirmed_until,
                failures: 0,
                final_attempted: false,
            });
        }
        Ok(self.episode.as_mut().unwrap())
    }

    pub(super) fn confirmed(&mut self, now: Instant) {
        self.episode = None;
        self.next_at = now + Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn instantaneous_failures_have_spacing_and_one_persisted_final_attempt() {
        let started = Instant::now();
        let until = started + Duration::from_secs(15);
        let mut retry = RetryState::new();
        let mut starts = Vec::new();
        let mut shortened = 0;
        loop {
            tokio::time::sleep_until(retry.next_at).await;
            let now = Instant::now();
            if now >= until {
                break;
            }
            let episode = retry.begin(until).unwrap();
            let call_until = episode
                .attempt_until(now)
                .expect("only the old deadline may end retries");
            starts.push(now);
            shortened += usize::from(call_until - now < Duration::from_millis(STORE_DEADLINE_MS));
            retry.next_at = episode.unavailable(now);
            // The episode survives every returned RetryAt, including the final latch.
            assert_eq!(retry.begin(until).unwrap().generation(), 1);
        }
        assert_eq!(Instant::now(), until);
        assert_eq!(shortened, 1);
        assert!(starts.windows(2).all(|pair| pair[1] > pair[0]));
        assert_eq!(starts[1] - starts[0], Duration::from_millis(250));
        assert_eq!(starts[2] - starts[1], Duration::from_millis(500));
        assert!(starts[2..]
            .windows(2)
            .all(|pair| pair[1] - pair[0] <= Duration::from_secs(1)));
        let maximum = 3 + ((until - started).as_millis() - 750).div_ceil(1_000) as usize;
        assert!(starts.len() <= maximum);
        assert!(retry.begin(until).unwrap().attempt_until(until).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn backoff_preserves_the_final_write_window() {
        for (remaining_ms, wait_ms) in [(650, 150), (400, 0)] {
            let mut retry = RetryState::new();
            let now = Instant::now();
            let until = now + Duration::from_millis(remaining_ms);
            let episode = retry.begin(until).unwrap();
            let prior_attempt = now - Duration::from_millis(STORE_DEADLINE_MS);
            let cutoff = until - Duration::from_millis(HEARTBEAT_INTERVAL_MS);
            assert_eq!(episode.attempt_until(prior_attempt), Some(cutoff));

            let final_attempt = episode.unavailable(now);
            assert_eq!(final_attempt, now + Duration::from_millis(wait_ms));
            assert_eq!(episode.attempt_until(final_attempt), Some(until));
            assert_eq!(episode.unavailable(final_attempt), until);
            assert_eq!(episode.attempt_until(final_attempt), None);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn final_immediate_failure_waits_for_deadline_instead_of_failing_early() {
        let mut retry = RetryState::new();
        let now = Instant::now();
        let until = now + Duration::from_millis(200);
        let episode = retry.begin(until).unwrap();
        assert!(episode.proof().is_none());
        assert_eq!(episode.attempt_until(now), Some(until));
        assert_eq!(episode.unavailable(now), until);
        assert!(episode.proof().unwrap().matches(1));
        assert_eq!(retry.begin(until).unwrap().attempt_until(now), None);
    }
}
