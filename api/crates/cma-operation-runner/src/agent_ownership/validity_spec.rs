use crate::ownership::authority_signal_result;

verus! {

pub open spec fn validity_signal_result<Deadline>(
    original: Validity<Deadline>,
    span: i128,
    signal: AuthoritySignal<&'static str>,
    next: Validity<Deadline>,
    action: AuthoritySignalAction<Deadline, HeartbeatMark<Deadline>, &'static str>,
) -> bool {
    let evidence = match original {
        Validity::Live { until, heartbeat_mark } => AuthorityObservation::Live {
            until,
            heartbeat_mark,
            remaining_ns: span,
        },
        Validity::ReceiverCancelled { .. } => AuthorityObservation::ReceiverCancelled,
        _ => AuthorityObservation::Closed,
    };
    &&& authority_signal_result(evidence, signal, action)
    &&& (action matches AuthoritySignalAction::Expire { until, heartbeat_mark } ==>
        (next matches Validity::Expired { previous_until, mark }
            && (previous_until, mark) == (until, heartbeat_mark)))
    &&& (action matches AuthoritySignalAction::Revoke(reason) ==> next == Validity::Revoked(reason))
    &&& (action matches AuthoritySignalAction::CancelReceiver { until, reason } ==>
        (next matches Validity::ReceiverCancelled { previous_until, source }
            && (previous_until, source) == (until, reason)))
    &&& ((action is Keep || action is AlreadyCancelled) ==> next == original)
}

pub open spec fn validity_retirement_state_result<Deadline>(
    value: Validity<Deadline>, tag: AuthorityRetirementState,
) -> bool {
    &&& (tag is Live <==> value is Live)
    &&& (tag is ReceiverCancelled <==> value is ReceiverCancelled)
    &&& (tag is Expired <==> value is Expired)
    &&& (tag is Retiring <==> value is Retiring)
    &&& (tag is RetryExpired <==> value is RetryExpired)
    &&& (tag is Unpublished <==> value is Unpublished)
    &&& (tag is Revoked <==> value is Revoked)
}

pub open spec fn validity_deadline_result<Deadline>(
    value: Validity<Deadline>, result: Option<Deadline>,
) -> bool {
    &&& (result is Some <==> value is Live)
    &&& (value matches Validity::Live { until, .. } ==> result == Some(until))
}

}
