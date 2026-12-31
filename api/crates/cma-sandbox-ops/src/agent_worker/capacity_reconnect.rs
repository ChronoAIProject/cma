use std::future::Future;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    state::{RecoveryPhase, RecoveryRequest, RecoveryWork},
};

use super::capacity_reconnect_rules::{
    capacity_reconnect_completion, capacity_reconnect_plan, CapacityReconnectEvidence,
    CapacityReconnectPlan, ReconnectAction,
};

// formal: blocked — Await the authorized recovery port only for the exact accepted request. | FnOnce returning Future, await and legacy CommitOutcome | capacity_reconnect_plan and capacity_reconnect_completion prove route and reply choices. | capacity_reconnect::only_completed_carrier_calls_recovery_with_the_same_request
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
            let recorded_completed = match run_accepted(request).await? {
                CommitOutcome::Recorded(work) => Some(work.phase == RecoveryPhase::Completed),
                CommitOutcome::KnownAbort | CommitOutcome::Unknown => None,
            };
            Ok(capacity_reconnect_completion(recorded_completed))
        }
    }
}
