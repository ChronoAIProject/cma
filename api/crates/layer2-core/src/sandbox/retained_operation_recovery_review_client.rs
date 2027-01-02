use super::*;

verus! {

#[allow(dead_code)]
fn check_retained_recovery_disposition() {
    let pending = retained_recovery(AgentOperationKind::RefreshContext, AgentOperationDelivery::DispatchFenced, ReplayEvidence::Pending);
    let changed = retained_recovery(AgentOperationKind::RefreshContext, AgentOperationDelivery::RecoveryRequired, ReplayEvidence::ContextIdentityChanged);
    let terminal = retained_recovery(AgentOperationKind::RefreshContext, AgentOperationDelivery::WriteConfirmed, ReplayEvidence::ExactReceipt);
    assert(matches!(pending, RecoveryAction::ReplayContext) && matches!(changed, RecoveryAction::RetireContext) && matches!(terminal, RecoveryAction::None));
}

#[allow(dead_code)]
fn recovery_client(kind: AgentOperationKind, delivery: AgentOperationDelivery) {
    let pending = retained_recovery(kind, delivery, ReplayEvidence::Pending);
    assert(!matches!(pending, RecoveryAction::ConfirmSettings | RecoveryAction::ConfirmContext | RecoveryAction::RetireContext));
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
    assert(matches!(observed, RecoveryAction::ConfirmContext)); // checks recovery_plan_is with recovery_client in retained_recovery_uses_durable_evidence
    let settled = retained_recovery(
        AgentOperationKind::UpdateSettings, AgentOperationDelivery::WriteConfirmed, ReplayEvidence::ExactReceipt,
    );
    assert(matches!(settled, RecoveryAction::None));
    let interrupt = retained_recovery(
        AgentOperationKind::Interrupt, AgentOperationDelivery::RecoveryRequired, ReplayEvidence::Pending,
    );
    assert(matches!(interrupt, RecoveryAction::ObserveInterrupt));
}

}
