verus! {

pub open spec fn turn_delivery_events_result(
    rollback: TurnPreWriteRollback, events: [Option<TurnDeliveryEvent>; 3],
) -> bool {
    &&& events@[0] == Some(TurnDeliveryEvent::Operation)
    &&& events@[2] == Some(TurnDeliveryEvent::Trigger)
    &&& ((events@[1] is None) <==> rollback is Skip)
    &&& (rollback is Skip || events@[1] == Some(TurnDeliveryEvent::Rollback(rollback)))
}

pub open spec fn turn_trigger_projection_result(
    sequence: u64, first: Option<TurnTriggerFirstMessage>, operation: Option<TurnTriggerOperation>,
    action: TurnTriggerProjection,
) -> bool {
    let eligible = first is Some && first->0.common_binding
        && first->0.fence == sequence
        && !(first->0.state is Completed || first->0.state is Failed || first->0.state is Observed);
    let evidence = operation is Some && operation->0.sequence == sequence
        && first->0.turn == Some(operation->0.turn);
    let state = operation->0.state;
    match action {
        TurnTriggerProjection::Skip => !eligible || (evidence && state is Fenced),
        TurnTriggerProjection::Conflict => eligible && !evidence,
        TurnTriggerProjection::ConfirmWrite => eligible && evidence && state is Confirmed,
        TurnTriggerProjection::ObserveExecution => eligible && evidence && state is Observed,
        TurnTriggerProjection::FailBeforeWrite => eligible && evidence && state is PreWriteFailed,
        TurnTriggerProjection::Recover => eligible && evidence && state is RecoveryRequired,
        TurnTriggerProjection::FailRuntimeLost => eligible && evidence && state is RuntimeLost,
    }
}

pub open spec fn turn_trigger_log_result(
    previous: TurnTriggerState, current: TurnTriggerState, append: bool,
) -> bool {
    append <==> previous != current
}

} // verus!
