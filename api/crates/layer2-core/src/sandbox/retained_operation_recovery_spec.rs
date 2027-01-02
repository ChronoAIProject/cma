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

}

#[path = "retained_operation_recovery_review_client.rs"]
mod retained_operation_recovery_review_client;
