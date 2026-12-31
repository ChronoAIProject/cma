verus! {

pub open spec fn active_turn_rule(status: AgentStatus, allowed: &[AgentStatus], turn: Option<u64>, result: ActiveTurn) -> bool {
    let admitted = exists|i: int| 0 <= i < allowed@.len() && #[trigger] allowed@[i] == status;
    match result {
        ActiveTurn::RefuseStatus => !admitted,
        ActiveTurn::NoTurn => admitted && (turn is None || turn == Some(0u64)),
        ActiveTurn::Current(sequence) => admitted && sequence > 0 && turn == Some(sequence),
    }
}

pub open spec fn first_message_reservation_rule(boundary: FirstMessageBoundary, delivery: Option<FirstMessageDelivery>, result: Option<FirstMessageDelivery>) -> bool {
    let terminal = delivery is None || delivery == Some(FirstMessageDelivery::Completed)
        || delivery == Some(FirstMessageDelivery::Failed);
    let has_dispatch_evidence = delivery == Some(FirstMessageDelivery::WriteConfirmed)
        || delivery == Some(FirstMessageDelivery::ExecutionObserved);
    if terminal || (boundary is Dispatch && has_dispatch_evidence) {
        result is None
    } else {
        result == delivery
    }
}

pub open spec fn operation_available_rule(skills: &[AgentSkillInstallStatus], operation: Option<(u64, AgentOperationDelivery)>, result: DispatchGate) -> bool {
    let pending = exists|i: int| 0 <= i < skills@.len() && (#[trigger] skills@[i]) is Pending;
    match result {
        DispatchGate::SkillPending => pending,
        DispatchGate::InProgress(sequence) => !pending && operation == Some((sequence, AgentOperationDelivery::DispatchFenced)),
        DispatchGate::RecoveryRequired(sequence) => !pending && operation == Some((sequence, AgentOperationDelivery::RecoveryRequired)),
        DispatchGate::Available => !pending && !(operation is Some && (operation->Some_0).1 is DispatchFenced)
            && !(operation is Some && (operation->Some_0).1 is RecoveryRequired),
    }
}

}
