use super::{HeartbeatError, OwnershipError};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("heartbeat_diagnostics_spec.rs");

// MongoDB v8.0 src/mongo/base/error_codes.yml names code 50 MaxTimeMSExpired.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MONGO_MAX_TIME_MS_EXPIRED: i32 = 50;

pub struct HeartbeatAttempt {
    started: Instant,
    until: Instant,
    phase_started: Instant,
    phase: &'static str,
    pub driver_code: Option<i32>,
    finished: bool,
}

impl HeartbeatAttempt {
    // formal: no decision — Sample the Tokio clock once and initialize the attempt fields.
    pub fn new(until: Instant) -> Self {
        let started = Instant::now();
        Self {
            started,
            until,
            phase_started: started,
            phase: "initial_budget",
            driver_code: None,
            finished: false,
        }
    }

    // formal: no decision — Assign the supplied readback deadline.
    pub fn readback_deadline(&mut self, until: Instant) {
        self.until = until;
    }

    // formal: no decision — Store the supplied phase and its clock sample.
    pub fn enter(&mut self, phase: &'static str) {
        self.phase = phase;
        self.phase_started = Instant::now();
    }

    // formal: blocked — Complete the attempt and emit the label from heartbeat_outcome using the Tokio clock and tracing. | lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    pub fn finish(mut self, error: Option<&HeartbeatError>) {
        self.finished = true;
        if let Some(outcome) = heartbeat_outcome(error, self.driver_code) {
            self.emit(outcome);
        }
    }

    // formal: blocked — Sample the Tokio clock once and convert its four elapsed values through heartbeat_diagnostic_millis before tracing. | lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    fn emit(&self, outcome: &'static str) {
        let now = Instant::now();
        tracing::warn!(
            target: "cma::store::agent_ownership::heartbeat",
            parent: None,
            stage = "member_heartbeat",
            phase = self.phase,
            outcome,
            driver_code = self.driver_code,
            budget_ms = heartbeat_diagnostic_millis(self.until.saturating_duration_since(self.started).as_millis()),
            elapsed_ms = heartbeat_diagnostic_millis((now - self.started).as_millis()),
            phase_ms = heartbeat_diagnostic_millis((now - self.phase_started).as_millis()),
            remaining_ms = heartbeat_diagnostic_millis(self.until.saturating_duration_since(now).as_millis()),
            "Membership heartbeat was not confirmed"
        );
    }
}

impl Drop for HeartbeatAttempt {
    // formal: blocked — Apply heartbeat_cancelled on drop and emit its label through tracing. | lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    fn drop(&mut self) {
        // The coordinator also bounds the store call and may drop it before
        // the inner timeout is observed.
        if let Some(outcome) = heartbeat_cancelled(self.finished) {
            self.emit(outcome);
        }
    }
}

// Rule — Preserve the low 64 bits of the elapsed milliseconds in the diagnostic field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_diagnostic_millis_result(millis, result)))]
pub fn heartbeat_diagnostic_millis(millis: u128) -> u64 {
    let observed = millis as u64;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((observed as u128) == millis % (1u128 << 64)) by (bit_vector)
            requires observed == millis as u64;
    }
    observed
}

/// Rule — A completed heartbeat is silent. A failure keeps its typed label, with a separate label for a server deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_outcome_result(error, driver_code, result)))]
pub fn heartbeat_outcome(
    error: Option<&HeartbeatError>,
    driver_code: Option<i32>,
) -> Option<&'static str> {
    let Some(error) = error else {
        return None;
    };
    let outcome = match error {
        HeartbeatError::Deadline if driver_code == Some(MONGO_MAX_TIME_MS_EXPIRED) => {
            "server_deadline"
        }
        HeartbeatError::Deadline => "deadline",
        HeartbeatError::Store(OwnershipError::Unavailable(_)) => "store_unavailable",
        HeartbeatError::Store(OwnershipError::Stale) => "stale",
        HeartbeatError::Store(OwnershipError::IncompatibleProtocol) => "incompatible",
        HeartbeatError::Store(OwnershipError::Invalid(_)) => "invalid",
    };
    Some(outcome)
}

/// Rule — Only an attempt that never reported completion emits a cancellation label on drop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_cancelled_result(finished, result)))]
pub fn heartbeat_cancelled(finished: bool) -> Option<&'static str> {
    if finished {
        None
    } else {
        Some("caller_cancelled")
    }
}
