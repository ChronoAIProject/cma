use std::future::Future;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    state::{RecoveryPhase, RecoveryRequest, RecoveryWork},
};

use super::capacity_reconnect_rules::{
    capacity_reconnect_completion, capacity_reconnect_plan, CapacityReconnectEvidence,
    CapacityReconnectPlan, CapacityReconnectReply, ReconnectAction,
};

// formal: blocked — Await the accepted recovery only for the original completed carrier and report the actual durable result. | Recovery Store future | capacity_reconnect_plan and capacity_reconnect_completion | capacity_reconnect::only_recorded_completion_reports_recovery
pub async fn reconnect_retained_capacity<Run, Reply>(
    evidence: CapacityReconnectEvidence<RecoveryRequest>,
    run_accepted: Run,
) -> Result<ReconnectAction, RecoveryError>
where
    Run: FnOnce(RecoveryRequest) -> Reply,
    Reply: Future<Output = Result<CommitOutcome<RecoveryWork>, RecoveryError>>,
{
    match capacity_reconnect_plan(evidence) {
        CapacityReconnectPlan::Return(action) => Ok(action),
        CapacityReconnectPlan::ConfirmAccepted(request) => {
            Ok(recorded_recovery_action(run_accepted(request).await?))
        }
    }
}

// formal: blocked — Classify the legacy Store commit and its actual persisted phase. | Layer 2 capacity recovery Store records | capacity_reconnect_completion admits only RecordedCompleted. | capacity_reconnect::only_recorded_completion_reports_recovery
pub(crate) fn recorded_recovery_action(outcome: CommitOutcome<RecoveryWork>) -> ReconnectAction {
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
    capacity_reconnect_completion(reply)
}
