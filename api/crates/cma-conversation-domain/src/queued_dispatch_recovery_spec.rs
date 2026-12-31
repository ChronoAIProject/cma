verus! {

/// The operation dispatched exactly this message and nobody settled it.
pub open spec fn dispatched_unsettled(message: QueuedDispatch<'_>, operation: DispatchOperation<'_>) -> bool {
    &&& message.first_unsettled && message.fenced && operation.fenced && operation.in_active_turn
    &&& message.fenced_at is Some && message.fenced_at->0@ == operation.fenced_at@
    &&& operation.payload_sha256 is Some && operation.payload_sha256->0@ == message.payload_sha256@
}

pub open spec fn queued_dispatch_recovery_rule(
    working: bool, message: Option<QueuedDispatch<'_>>, operation: Option<DispatchOperation<'_>>,
    observed_seconds: Option<u64>, grace_seconds: u64, recovery: QueuedDispatchRecovery,
) -> bool {
    let known = message is Some && operation is Some;
    let timed = known && operation->0.fenced_seconds is Some;
    &&& recovery is Absent <==> message is None
    &&& recovery is InvalidFence <==> known && operation->0.fenced_seconds is None
    &&& recovery is InvalidObservation <==> timed && observed_seconds is None
    &&& recovery is Recover <==> timed && observed_seconds is Some && working && dispatched_unsettled(message->0, operation->0)
        && operation->0.fenced_seconds->0 + grace_seconds <= observed_seconds->0
}

}
