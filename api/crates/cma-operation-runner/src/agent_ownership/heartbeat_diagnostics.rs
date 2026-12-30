use super::{HeartbeatError, Instant, OwnershipError};

pub(super) struct HeartbeatAttempt {
    started: Instant,
    until: Instant,
    phase_started: Instant,
    phase: &'static str,
    pub(super) driver_code: Option<i32>,
    finished: bool,
}

impl HeartbeatAttempt {
    pub(super) fn new(until: Instant) -> Self {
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

    pub(super) fn readback_deadline(&mut self, until: Instant) {
        self.until = until;
    }

    pub(super) fn enter(&mut self, phase: &'static str) {
        self.phase = phase;
        self.phase_started = Instant::now();
    }

    pub(super) fn finish(mut self, error: Option<&HeartbeatError>) {
        self.finished = true;
        let outcome = match error {
            None => return,
            Some(HeartbeatError::Deadline) if self.driver_code == Some(50) => "server_deadline",
            Some(HeartbeatError::Deadline) => "deadline",
            Some(HeartbeatError::Store(OwnershipError::Unavailable(_))) => "store_unavailable",
            Some(HeartbeatError::Store(OwnershipError::Stale)) => "stale",
            Some(HeartbeatError::Store(OwnershipError::IncompatibleProtocol)) => "incompatible",
            Some(HeartbeatError::Store(OwnershipError::Invalid(_))) => "invalid",
        };
        self.emit(outcome);
    }

    fn emit(&self, outcome: &'static str) {
        let now = Instant::now();
        tracing::warn!(
            target: "cma::store::agent_ownership::heartbeat",
            parent: None,
            stage = "member_heartbeat",
            phase = self.phase,
            outcome,
            driver_code = self.driver_code,
            budget_ms = self.until.saturating_duration_since(self.started).as_millis() as u64,
            elapsed_ms = (now - self.started).as_millis() as u64,
            phase_ms = (now - self.phase_started).as_millis() as u64,
            remaining_ms = self.until.saturating_duration_since(now).as_millis() as u64,
            "Membership heartbeat was not confirmed"
        );
    }
}

impl Drop for HeartbeatAttempt {
    fn drop(&mut self) {
        // The coordinator also bounds the store call and may drop it before
        // the inner timeout is observed.
        if !self.finished {
            self.emit("caller_cancelled");
        }
    }
}
