use super::{heartbeat_retry::TransientEpisode, remaining_ns, Validity};
use crate::ownership::{retry_expiry_mark, RetryExpiryEvidence};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provenance_spec.rs");

/// The heartbeat episode and exact local deadline observed while the owner was live.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeartbeatMark<Deadline = Instant> {
    episode: u64,
    until: Deadline,
}

/// Evidence checked against the expired owner's heartbeat mark.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedRetryExpiry<Deadline = Instant>(HeartbeatMark<Deadline>);

impl Validity {
    // formal: blocked — Use the native Tokio bound with signal_at_span through observe, then apply with_heartbeat_mark. | retry_expiry_requires_the_exact_mark_generation_and_deadline
    pub fn mark_heartbeat(&mut self, now: Instant, episode: u64) {
        self.observe(now);
        *self = with_heartbeat_mark(*self, episode);
    }

    // formal: blocked — Project the native Tokio spans for validity_signal_at_span and select_retry_expiry_mark. | retry_expiry_requires_the_exact_mark_generation_and_deadline
    pub fn retire_retry_expiry(&mut self, now: Instant, episode: TransientEpisode) -> bool {
        self.observe(now);
        let delta = match *self {
            Self::Expired {
                previous_until,
                mark: Some(mark),
            } => remaining_ns(mark.until, previous_until),
            _ => 0,
        };
        let Some(mark) = select_retry_expiry_mark(*self, episode.generation(), delta) else {
            return false;
        };
        *self = Self::RetryExpired {
            proof: TrustedRetryExpiry(mark),
        };
        true
    }
}

// Rule — Only an authority still live after observing its deadline can record the heartbeat episode. The mark binds that episode to that unchanged deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_heartbeat_mark_result(state, episode, result)))]
pub fn with_heartbeat_mark<Deadline: Copy>(
    state: Validity<Deadline>,
    episode: u64,
) -> Validity<Deadline> {
    match state {
        Validity::Live { until, .. } => Validity::Live {
            until,
            heartbeat_mark: Some(HeartbeatMark { episode, until }),
        },
        _ => state,
    }
}

// Rule — Select the complete retained mark only from expiry with the current generation and zero deadline delta.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_retry_expiry_result(state, generation, delta, result)))]
pub fn select_retry_expiry_mark<Deadline: Copy>(
    state: Validity<Deadline>,
    generation: u64,
    delta: i128,
) -> Option<HeartbeatMark<Deadline>> {
    let Validity::Expired {
        mark: Some(mark), ..
    } = state
    else {
        return None;
    };
    let evidence = RetryExpiryEvidence {
        generation: mark.episode,
        deadline_delta_ns: delta,
    };
    if retry_expiry_mark(generation, Some(evidence)).is_some() {
        Some(mark)
    } else {
        None
    }
}
