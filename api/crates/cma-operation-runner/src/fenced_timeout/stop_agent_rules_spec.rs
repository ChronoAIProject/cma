verus! {

pub open spec fn stop_action_result<Lease, Reply, Retry, Error>(
    custody: Result<Lease, Error>,
    reply: StopReply<Reply, Retry>,
    action: StopAction<Lease, Reply, Retry, Error>,
) -> bool {
    match action {
        StopAction::RefuseCustody(error) => custody == Err(error),
        StopAction::Settle { lease, reply: observed } =>
            custody == Ok(lease) && reply == StopReply::Accepted(observed),
        StopAction::Retry { lease, error } =>
            custody == Ok(lease) && reply == StopReply::Failed(error),
        StopAction::StaleFence => custody is Ok && reply is StaleFence,
        StopAction::Superseded => custody is Ok && reply is AccessRevoked,
        StopAction::AwaitingQuiescence => custody is Ok && reply is TimedOut,
    }
}

pub open spec fn stop_reply_result<Reply, Retry>(
    observed: StopDispatch<Reply, Retry>,
    result: Option<StopReply<Reply, Retry>>,
) -> bool {
    match result {
        None => observed is CustodyLost,
        Some(reply) => observed == StopDispatch::Reply(reply),
    }
}

}
