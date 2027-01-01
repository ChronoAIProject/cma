//! Count only the durable completion reported for an accepted capacity request.

use layer2_core::sandbox::agent_capacity_recovery::{ports::CommitOutcome, state::RecoveryWork};

use crate::agent_worker::{
    capacity_reconnect::recorded_recovery_action, capacity_reconnect_rules::ReconnectAction,
};

// formal: blocked — Count an accepted attempt only when the original Store reply reports a recorded completion. | Layer 2 capacity recovery Store records | capacity_reconnect_completion admits only RecordedCompleted. | capacity_scheduler::counts_only_recorded_completed_capacity_work
pub fn counts_recorded_completion(outcome: CommitOutcome<RecoveryWork>) -> bool {
    matches!(
        recorded_recovery_action(outcome),
        ReconnectAction::Recovered
    )
}
