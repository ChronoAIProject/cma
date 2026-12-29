verus! {

pub(super) open spec fn blocking(delivery: AgentOperationDelivery) -> bool {
    matches!(delivery, AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::RecoveryRequired)
}

pub(super) open spec fn recovery_plan_is(
    kind: AgentOperationKind,
    delivery: AgentOperationDelivery,
    evidence: ReplayEvidence,
    result: RecoveryAction,
) -> bool {
    let blocked = blocking(delivery);
    let receipt = matches!(evidence, ReplayEvidence::ExactReceipt);
    let changed = matches!(evidence, ReplayEvidence::ContextIdentityChanged);
    let settings = matches!(kind, AgentOperationKind::UpdateSettings);
    let context = matches!(kind, AgentOperationKind::RefreshContext);
    let interrupt = matches!(kind, AgentOperationKind::Interrupt);
    &&& (matches!(result, RecoveryAction::None) == !blocked)
    &&& (matches!(result, RecoveryAction::ObserveTurn) == (blocked && !settings && !context && !interrupt))
    &&& (matches!(result, RecoveryAction::ObserveInterrupt) == (blocked && interrupt))
    &&& (matches!(result, RecoveryAction::ReplaySettings) == (blocked && settings && !receipt))
    &&& (matches!(result, RecoveryAction::ConfirmSettings) == (blocked && settings && receipt))
    &&& (matches!(result, RecoveryAction::ReplayContext | RecoveryAction::ConfirmContext) == (blocked && context && !changed))
    &&& (blocked && context && !changed ==> matches!(result, RecoveryAction::ConfirmContext) == receipt)
    &&& (matches!(result, RecoveryAction::RetireContext) == (blocked && context && changed))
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

}
