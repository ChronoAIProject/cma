use std::future::Future;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    state::{RecoveryPhase, RecoveryRequest, RecoveryWork},
};

use super::capacity_reconnect_rules::{
    capacity_reconnect_completion, capacity_reconnect_plan, CapacityReconnectEvidence,
    CapacityReconnectPlan, CapacityReconnectReply, ReconnectAction,
};

// formal: core — Use capacity_reconnect_plan to await the exact accepted request and pass the observed commit and phase tags to the completion rule | agent_worker::capacity_reconnect_rules::capacity_reconnect_completion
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
            let reply = match run_accepted(request).await? {
                CommitOutcome::Recorded(work) => match work.phase {
                    RecoveryPhase::Admitted => CapacityReconnectReply::RecordedAdmitted,
                    RecoveryPhase::Attaching => CapacityReconnectReply::RecordedAttaching,
                    RecoveryPhase::Completed => CapacityReconnectReply::RecordedCompleted,
                    RecoveryPhase::Superseded => CapacityReconnectReply::RecordedSuperseded,
                },
                CommitOutcome::KnownAbort => CapacityReconnectReply::KnownAbort,
                CommitOutcome::Unknown => CapacityReconnectReply::Unknown,
            };
            Ok(capacity_reconnect_completion(reply))
        }
    }
}
