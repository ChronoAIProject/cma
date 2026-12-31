//! Debug records for writes to the Manager member document and their admission.

use super::member_turns::{admission_end, timing_is_recorded, AdmissionEnd};
use super::remaining_ns;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::Instant;

pub const TARGET: &str = "cma_member_write";

// formal: blocked — Read the subscriber's debug switch for the member write target through the tracing macro. | member_turns::an_admission_is_recorded_only_while_its_debug_target_is_on
pub fn enabled() -> bool {
    tracing::enabled!(target: TARGET, tracing::Level::DEBUG)
}

// formal: no decision — Format the SHA-256 digest of the original bytes.
pub fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// formal: no decision — Take the next process-local diagnostic number.
pub fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

// formal: no decision — Report whole microseconds and saturate at the largest value.
pub fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

pub struct AdmissionTiming {
    pub(super) id: u64,
    member: String,
    operation: &'static str,
    enqueued: Instant,
    deadline: Instant,
    acquired: Option<Instant>,
}

impl AdmissionTiming {
    // formal: core — Start one record only if timing_is_recorded accepts the subscriber's switch. | tracing | The switch is read once, before the record exists. | agent_ownership::member_turns::timing_is_recorded
    pub fn start(
        member: &str,
        operation: &'static str,
        enqueued: Instant,
        deadline: Instant,
    ) -> Option<Self> {
        if !timing_is_recorded(enabled()) {
            return None;
        }
        Some(Self {
            id: next_id(),
            member: hash(member),
            operation,
            enqueued,
            deadline,
            acquired: None,
        })
    }

    // formal: no decision — Store the supplied clock sample.
    pub fn acquired(&mut self, now: Instant) {
        self.acquired = Some(now);
    }
}

impl Drop for AdmissionTiming {
    // formal: core — Name how the admission ended from its own clock samples, then record it. | tokio clock and tracing | One sample decides the end and both durations. | agent_ownership::member_turns::admission_end
    fn drop(&mut self) {
        let now = Instant::now();
        let held = self.acquired.map(|at| now - at);
        let end = admission_end(
            held.map(|held| held.as_nanos()),
            remaining_ns(self.deadline, now),
        );
        let outcome = match end {
            AdmissionEnd::Released => "released",
            AdmissionEnd::QueueDeadline => "queue_deadline",
            AdmissionEnd::QueueCancelled => "queue_cancelled",
        };
        tracing::debug!(target: TARGET, parent: None,
            operation = self.operation,
            permit_id = self.id,
            member_sha256 = self.member,
            outcome,
            queue_wait_us = micros(self.acquired.unwrap_or(now) - self.enqueued),
            permit_hold_us = held.map(micros),
            "Manager member admission finished"
        );
    }
}
