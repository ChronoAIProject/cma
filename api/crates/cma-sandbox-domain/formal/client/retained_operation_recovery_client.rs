use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationKind};
use cma_sandbox_domain::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};
use vstd::prelude::*;

verus! {

pub fn check_retained_recovery(kind: AgentOperationKind, delivery: AgentOperationDelivery) {
    let pending = retained_recovery(kind, delivery, ReplayEvidence::Pending);
    assert(!matches!(pending, RecoveryAction::ConfirmSettings | RecoveryAction::ConfirmContext | RecoveryAction::RetireContext)); // checks recovery_plan_is with retained_operation_recovery_client::check_retained_recovery in retained_operation_recovery::retained_recovery_keeps_absolute_and_turn_actions_distinct
    assert(matches!(pending, RecoveryAction::None) == matches!(
        delivery,
        AgentOperationDelivery::WriteConfirmed | AgentOperationDelivery::ExecutionObserved
        | AgentOperationDelivery::PreWriteFailed | AgentOperationDelivery::RuntimeLost
    ));
    let replay = retained_recovery(
        AgentOperationKind::RefreshContext, AgentOperationDelivery::DispatchFenced, ReplayEvidence::Pending,
    );
    assert(matches!(replay, RecoveryAction::ReplayContext));
    let observed = retained_recovery(
        AgentOperationKind::RefreshContext, AgentOperationDelivery::RecoveryRequired, ReplayEvidence::ExactReceipt,
    );
    assert(matches!(observed, RecoveryAction::ConfirmContext));
    let settled = retained_recovery(
        AgentOperationKind::UpdateSettings, AgentOperationDelivery::WriteConfirmed, ReplayEvidence::ExactReceipt,
    );
    assert(matches!(settled, RecoveryAction::None));
    let interrupt = retained_recovery(
        AgentOperationKind::Interrupt, AgentOperationDelivery::RecoveryRequired, ReplayEvidence::Pending,
    );
    assert(matches!(interrupt, RecoveryAction::ObserveInterrupt));
}

} // verus!
