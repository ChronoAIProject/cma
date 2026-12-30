//! Wake the lifecycle worker for durable in-flight work and replay terminal receipts.

use crate::lifecycle_submission_rules::{lifecycle_submission_outcome, SubmissionOutcome};
use tokio::sync::Notify;

// formal: blocked — The Notify and tracing effects follow the exact receipt selected by lifecycle_submission_outcome. | lifecycle_submission::terminal_replay_preserves_bytes_without_waking_the_scheduler
pub fn publish_submission(
    wake: &Notify,
    id: String,
    phase: String,
    terminal: Option<(u16, Vec<u8>)>,
    shard_id: u16,
) -> SubmissionOutcome {
    let outcome = lifecycle_submission_outcome(id, phase, terminal);
    match &outcome {
        SubmissionOutcome::InFlight { id, status } => {
            wake.notify_one();
            tracing::debug!(operation = %id, %status, shard_id, "creation scheduler notified after durable admission");
        }
        SubmissionOutcome::Terminal { id, status, .. } => {
            tracing::debug!(operation = %id, status, "replaying terminal creation receipt");
        }
    }
    outcome
}
