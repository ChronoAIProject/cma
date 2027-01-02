use cma_core_store::credit_standing::owner_pause::drain_agent::{
    CreditPauseOperationState, CreditPauseSkillState,
    FirstMessageDelivery as ObservedFirstMessageDelivery,
};
use layer2_core::sandbox::{AgentOperationDelivery, AgentSkillInstallStatus, FirstMessageDelivery};

// formal: no decision — Carry each persisted AgentSkillInstallStatus variant to the matching rule input.
pub(super) fn skill_state(state: AgentSkillInstallStatus) -> CreditPauseSkillState {
    match state {
        AgentSkillInstallStatus::Pending => CreditPauseSkillState::Pending,
        AgentSkillInstallStatus::Installed => CreditPauseSkillState::Installed,
        AgentSkillInstallStatus::Failed => CreditPauseSkillState::Failed,
    }
}

// formal: no decision — Carry each persisted AgentOperationDelivery variant to the matching rule input.
pub(super) fn operation_state(state: AgentOperationDelivery) -> CreditPauseOperationState {
    match state {
        AgentOperationDelivery::DispatchFenced => CreditPauseOperationState::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => CreditPauseOperationState::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => CreditPauseOperationState::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => CreditPauseOperationState::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => CreditPauseOperationState::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => CreditPauseOperationState::RuntimeLost,
    }
}

// formal: no decision — Carry each persisted FirstMessageDelivery variant to the matching rule input.
pub(super) fn first_message_state(state: FirstMessageDelivery) -> ObservedFirstMessageDelivery {
    match state {
        FirstMessageDelivery::Queued => ObservedFirstMessageDelivery::Queued,
        FirstMessageDelivery::DispatchFenced => ObservedFirstMessageDelivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => ObservedFirstMessageDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => ObservedFirstMessageDelivery::ExecutionObserved,
        FirstMessageDelivery::Completed => ObservedFirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed => ObservedFirstMessageDelivery::Failed,
        FirstMessageDelivery::RecoveryRequired => ObservedFirstMessageDelivery::RecoveryRequired,
    }
}
