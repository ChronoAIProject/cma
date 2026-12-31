//! Count only the durable completion reported for an accepted capacity request.

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::CommitOutcome,
    state::{RecoveryPhase, RecoveryWork},
};

use crate::agent_worker::capacity_reconnect_rules::{
    capacity_reconnect_completion, CapacityReconnectReply, ReconnectAction,
};

// formal: core — Project the actual commit and persisted phase to capacity_reconnect_completion. | agent_worker::capacity_reconnect_rules::capacity_reconnect_completion
pub fn counts_recorded_completion(outcome: CommitOutcome<RecoveryWork>) -> bool {
    let reply = match outcome {
        CommitOutcome::Recorded(work) => match work.phase {
            RecoveryPhase::Admitted => CapacityReconnectReply::RecordedAdmitted,
            RecoveryPhase::Attaching => CapacityReconnectReply::RecordedAttaching,
            RecoveryPhase::Completed => CapacityReconnectReply::RecordedCompleted,
            RecoveryPhase::Superseded => CapacityReconnectReply::RecordedSuperseded,
        },
        CommitOutcome::KnownAbort => CapacityReconnectReply::KnownAbort,
        CommitOutcome::Unknown => CapacityReconnectReply::Unknown,
    };
    matches!(
        capacity_reconnect_completion(reply),
        ReconnectAction::Recovered
    )
}
