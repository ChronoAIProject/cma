use super::{remaining_ns, HEARTBEAT_INTERVAL_MS, STORE_DEADLINE_MS};
use crate::ownership::{
    heartbeat_attempt_admission, heartbeat_episode_start, heartbeat_retry_spacing_ms,
    heartbeat_retry_wake_bound, heartbeat_transient_generation, heartbeat_transient_retry,
    heartbeat_wake_interval_ns, heartbeat_write_window, HeartbeatAttemptAdmission,
    HeartbeatEpisodeStart, HeartbeatRetryWake, HeartbeatWakeBound, HeartbeatWriteWindow,
};
use cma_sandbox_domain::ownership::OwnershipError;
use std::time::Duration;
use tokio::time::Instant;

// Reserve time for both the MongoDB command and its response margin.
pub const FINAL_HEARTBEAT_WINDOW: Duration = Duration::from_millis(500);
const FIRST_RETRY_SPACING: Duration = Duration::from_millis(heartbeat_retry_spacing_ms(0));
// A batch and the next heartbeat run serially. Leave two usable attempts
// plus their spacing so a late timer wake cannot force the final latch.
pub const HEARTBEAT_RETRY_BUDGET: Duration = FINAL_HEARTBEAT_WINDOW
    .saturating_mul(2)
    .saturating_add(FIRST_RETRY_SPACING);

pub struct RetryState {
    generation: u64,
    episode: Option<Episode>,
    next_at: Instant,
}

pub struct Episode {
    generation: u64,
    started: Instant,
    confirmed_until: Instant,
    failures: u32,
    final_attempted: bool,
}

/// Only a coordinator episode that observed a typed transient failure mints this.
#[derive(Clone, Copy)]
pub struct TransientEpisode {
    generation: u64,
}

impl TransientEpisode {
    // formal: no decision — Return the generation carried by the typed evidence.
    pub fn generation(self) -> u64 {
        self.generation
    }
}

impl Episode {
    // formal: no decision — Return the generation carried by the live episode.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    // formal: no decision — Return the observed start of this retry episode.
    pub fn started(&self) -> Instant {
        self.started
    }

    // formal: no decision — Return the existing confirmed deadline.
    pub fn confirmed_until(&self) -> Instant {
        self.confirmed_until
    }

    // formal: no decision — Return the number of recorded transient failures.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    // formal: blocked — Wrap the runner's exact generation in the coordinator's private transient evidence. | a_live_episode_is_reused_at_the_generation_limit
    pub fn proof(&self) -> Option<TransientEpisode> {
        heartbeat_transient_generation(self.failures, self.generation)
            .map(|generation| TransientEpisode { generation })
    }

    // formal: blocked — Use heartbeat_attempt_admission before and after projecting the Tokio span, then apply heartbeat_write_window to the exact live span. | first_write_reserve_and_final_latch_use_exact_deadlines
    pub fn attempt_until(&mut self, now: Instant) -> Option<Instant> {
        let admission = match heartbeat_attempt_admission(self.final_attempted, None) {
            HeartbeatAttemptAdmission::ReadSpan => heartbeat_attempt_admission(
                self.final_attempted, Some(remaining_ns(self.confirmed_until, now)),
            ),
            result => result,
        };
        let HeartbeatAttemptAdmission::Live(remaining) = admission else {
            return None;
        };
        let full = now + Duration::from_millis(STORE_DEADLINE_MS);
        // Do not cancel a pending write just to reserve an extra cleanup
        // margin. Cancellation itself pins the writer until its session settles.
        let window = heartbeat_write_window(
            remaining,
            self.failures,
            STORE_DEADLINE_MS,
            FINAL_HEARTBEAT_WINDOW.as_nanos() as u64,
        );
        match window {
            HeartbeatWriteWindow::ShareLease { reserve_ns } => {
                Some(self.confirmed_until - Duration::from_nanos(reserve_ns))
            }
            HeartbeatWriteWindow::UseStoreBudget { latch_final } => {
                self.final_attempted = latch_final;
                Some(full.min(self.confirmed_until))
            }
        }
    }

    // formal: blocked — Apply heartbeat_transient_retry to the live episode and heartbeat_retry_wake_bound to the signed differences between its sampled Instants. | transient_retry_keeps_the_first_failure_cutoff_and_final_latch
    pub fn unavailable(&mut self, now: Instant) -> Instant {
        let plan = heartbeat_transient_retry(
            self.failures,
            self.final_attempted,
            self.confirmed_until
                .saturating_duration_since(now)
                .as_nanos(),
            Duration::from_millis(STORE_DEADLINE_MS).as_nanos() as u64,
        );
        self.failures = plan.failures;
        let from = match plan.wake {
            HeartbeatRetryWake::ConfirmedExpiry => return self.confirmed_until,
            HeartbeatRetryWake::FromEpisodeStart => self.started,
            HeartbeatRetryWake::FromReport => now,
        };
        let final_window = self.confirmed_until - FINAL_HEARTBEAT_WINDOW;
        let proposed = from + Duration::from_millis(plan.spacing_ms);
        match heartbeat_retry_wake_bound(remaining_ns(proposed, now), remaining_ns(final_window, now)) {
            HeartbeatWakeBound::Now => now,
            HeartbeatWakeBound::Proposed => proposed,
            HeartbeatWakeBound::FinalWindow => final_window,
        }
    }
}

impl Default for RetryState {
    // formal: blocked — Initialize the retry wake with the current Tokio clock. | confirmed_short_lease_preserves_retry_room_without_hot_looping
    fn default() -> Self {
        Self {
            generation: 0,
            episode: None,
            next_at: Instant::now(),
        }
    }
}

impl RetryState {
    // formal: no decision — Report whether the coordinator is retaining an episode.
    pub fn has_episode(&self) -> bool {
        self.episode.is_some()
    }

    // formal: no decision — Return the stored wake time.
    pub fn next_at(&self) -> Instant {
        self.next_at
    }

    // formal: no decision — Assign the wake time returned by the retry plan.
    pub fn defer_until(&mut self, next_at: Instant) {
        self.next_at = next_at;
    }

    // formal: blocked — Keep the episode or initialize it with a Tokio clock sample after generation admission. | a_live_episode_is_reused_at_the_generation_limit
    pub fn begin(&mut self, confirmed_until: Instant) -> Result<&mut Episode, OwnershipError> {
        match heartbeat_episode_start(self.episode.is_some(), self.generation) {
            HeartbeatEpisodeStart::Keep => {}
            HeartbeatEpisodeStart::Start(generation) => {
                self.generation = generation;
                self.episode = Some(Episode {
                    generation,
                    started: Instant::now(),
                    confirmed_until,
                    failures: 0,
                    final_attempted: false,
                });
            }
            HeartbeatEpisodeStart::Exhausted => {
                return Err(OwnershipError::Invalid(
                    "heartbeat episode exhausted".into(),
                ));
            }
        }
        Ok(self.episode.as_mut().unwrap())
    }

    // formal: blocked — Convert the Tokio span into a bounded wake interval and apply the original absolute deadline. | confirmed_short_lease_preserves_retry_room_without_hot_looping
    pub fn confirmed(&mut self, started: Instant, until: Instant) {
        self.episode = None;
        // A short receipt must not spend the batch's reserved retry window
        // waiting for the next normal tick. Bound the rate of short renewals.
        let interval = heartbeat_wake_interval_ns(
            until.saturating_duration_since(started).as_nanos(),
            HEARTBEAT_RETRY_BUDGET.as_nanos() as u64,
            FIRST_RETRY_SPACING.as_nanos() as u64,
            Duration::from_millis(HEARTBEAT_INTERVAL_MS).as_nanos() as u64,
        );
        self.next_at = (started + Duration::from_nanos(interval)).min(until);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn confirmed_short_lease_preserves_retry_room_without_hot_looping() {
        let mut state = RetryState::default();
        let started = Instant::now();
        for (ttl_ms, wake_ms) in [(15_000, 3_000), (3_600, 2_350), (1_000, 250), (100, 100)] {
            state.confirmed(started, started + Duration::from_millis(ttl_ms));
            assert_eq!(state.next_at, started + Duration::from_millis(wake_ms));
        }
        let tick = Duration::from_nanos(1);
        let until = started + Duration::from_millis(1_500) + tick;
        state.confirmed(started, until);
        assert_eq!(state.next_at, started + Duration::from_millis(250) + tick);
    }

    #[tokio::test(start_paused = true)]
    async fn first_write_reserve_and_final_latch_use_exact_deadlines() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let ns = Duration::from_nanos(1);
        for (remaining, write_for, final_attempted) in [
            (ms(2500), Some(ms(2000)), false),
            (ms(2500) - ns, Some(ms(1500) - ns), false),
            (ms(1000), Some(ms(500)), false),
            (ms(1000) - ns, Some(ms(1000) - ns), false),
            (ms(750), Some(ms(750)), false),
            (ms(750) - ns, Some(ms(750) - ns), true),
            (ns, Some(ns), true),
            (Duration::ZERO, None, false),
        ] {
            let mut retry = RetryState::default();
            let episode = retry.begin(now + remaining).unwrap();
            assert_eq!(episode.attempt_until(now), write_for.map(|span| now + span));
            assert_eq!(episode.final_attempted, final_attempted, "{remaining:?}");
        }
        let mut retry = RetryState::default();
        let episode = retry.begin(now - ns).unwrap();
        assert_eq!(episode.attempt_until(now), None);
        assert!(!episode.final_attempted);
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_episode_is_reused_at_the_generation_limit() {
        let mut retry = RetryState::default();
        let started = Instant::now();
        let original_deadline = started + Duration::from_secs(15);
        let subsequent_deadline = started + Duration::from_secs(30);
        retry.generation = u64::MAX - 1;

        let started_episode = retry.begin(original_deadline).unwrap();
        assert_eq!(started_episode.generation(), u64::MAX);
        assert_eq!(started_episode.confirmed_until, original_deadline);
        assert!(started_episode.proof().is_none());
        let retained_episode = retry.begin(subsequent_deadline).unwrap();
        assert_eq!(retained_episode.generation(), u64::MAX);
        assert_eq!(retained_episode.confirmed_until, original_deadline);

        retry.confirmed(started, subsequent_deadline);
        let next_at = retry.next_at;
        assert!(matches!(
            retry.begin(subsequent_deadline),
            Err(OwnershipError::Invalid(detail)) if detail == "heartbeat episode exhausted"
        ));
        assert!(retry.episode.is_none());
        assert_eq!(retry.generation, u64::MAX);
        assert_eq!(retry.next_at, next_at);
    }

    #[tokio::test(start_paused = true)]
    async fn instantaneous_failures_have_spacing_and_one_persisted_final_attempt() {
        let started = Instant::now();
        let until = started + Duration::from_secs(15);
        let mut retry = RetryState::default();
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
        for (remaining_ms, wait_ms, reserve_ms) in [(650, 150, 650), (400, 0, 1000)] {
            let mut retry = RetryState::default();
            let now = Instant::now();
            let until = now + Duration::from_millis(remaining_ms);
            let episode = retry.begin(until).unwrap();
            let prior_attempt = now - Duration::from_millis(STORE_DEADLINE_MS);
            let cutoff = until - Duration::from_millis(reserve_ms);
            assert_eq!(episode.attempt_until(prior_attempt), Some(cutoff));

            let final_attempt = episode.unavailable(now);
            assert_eq!(final_attempt, now + Duration::from_millis(wait_ms));
            assert_eq!(episode.attempt_until(final_attempt), Some(until));
            assert_eq!(episode.unavailable(final_attempt), until);
            assert_eq!(episode.attempt_until(final_attempt), None);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn transient_retry_keeps_the_first_failure_cutoff_and_final_latch() {
        let now = Instant::now();
        let started = now - Duration::from_millis(100);
        let budget = Duration::from_millis(2_000);
        let boundary = now + budget;
        let before = boundary - Duration::from_nanos(1);

        for (failures, final_attempted, confirmed_until, expected_count, expected_wake) in [
            (0, false, boundary, 1, now + Duration::from_millis(250)),
            (0, false, before, 1, now + Duration::from_millis(150)),
            (1, false, before, 2, now + Duration::from_millis(500)),
            (
                u32::MAX,
                false,
                before,
                u32::MAX,
                now + Duration::from_secs(1),
            ),
            (1, true, started, 2, started),
        ] {
            let mut episode = Episode {
                generation: 1,
                started,
                confirmed_until,
                failures,
                final_attempted,
            };
            assert_eq!(episode.unavailable(now), expected_wake);
            assert_eq!(episode.failures, expected_count);
            assert_eq!(episode.final_attempted, final_attempted);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn final_immediate_failure_waits_for_deadline_instead_of_failing_early() {
        let mut retry = RetryState::default();
        let now = Instant::now();
        let until = now + Duration::from_millis(200);
        let episode = retry.begin(until).unwrap();
        assert!(episode.proof().is_none());
        assert_eq!(episode.attempt_until(now), Some(until));
        assert_eq!(episode.unavailable(now), until);
        assert_eq!(episode.proof().unwrap().generation(), 1);
        assert_eq!(retry.begin(until).unwrap().attempt_until(now), None);
    }
}
