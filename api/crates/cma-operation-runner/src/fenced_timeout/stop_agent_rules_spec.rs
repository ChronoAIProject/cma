verus! {

pub open spec fn stop_reply_result<R, F>(
    dispatch: StopDispatch<R, F>,
    result: Option<StopReply<R, F>>,
) -> bool {
    &&& (result is None <==> dispatch is CustodyLost)
    &&& (dispatch matches StopDispatch::Reply(reply) ==> result == Some(reply))
}

pub open spec fn stop_action_result<L, R, F, E>(
    custody: Result<L, E>,
    reply: StopReply<R, F>,
    action: StopAction<L, R, F, E>,
) -> bool {
    &&& (custody matches Err(error) ==> action == StopAction::RefuseCustody(error))
    &&& (custody matches Ok(lease) ==> {
        &&& (reply matches StopReply::Accepted(reply) ==> action == StopAction::Validate { lease, reply })
        &&& (reply matches StopReply::Failed(error) ==> action == StopAction::Retry { lease, error })
        &&& (action is StaleFence <==> reply is StaleFence)
        &&& (action is Superseded <==> reply is AccessRevoked)
        &&& (action is AwaitingQuiescence <==> reply is TimedOut)
    })
}

pub open spec fn stop_wait_result(
    watching: bool,
    now_ms: i64,
    deadline_ms: i64,
    lease_until_ms: i64,
    result: Option<u64>,
) -> bool {
    let before_deadline = watching && now_ms < deadline_ms;
    let boundary = if before_deadline { deadline_ms } else { lease_until_ms };
    let remaining = boundary as int - now_ms as int;
    &&& (result is None <==> remaining <= 0)
    &&& (result matches Some(ms) ==> ms as int == (if remaining > i64::MAX as int { i64::MAX as int } else { remaining }))
}

pub open spec fn stop_validation_result<L, Receipt, E>(
    lease: L, receipt: Result<Receipt, E>, plan: StopContinuation<L, Receipt, E>,
) -> bool {
    &&& (receipt matches Ok(exact) ==> plan == StopContinuation::Settle { lease, receipt: exact })
    &&& (receipt matches Err(error) ==> plan == StopContinuation::Refuse(error))
}

}
