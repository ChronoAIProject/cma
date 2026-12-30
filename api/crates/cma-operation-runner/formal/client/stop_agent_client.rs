use cma_operation_runner::fenced_timeout::stop_agent_rules::{stop_action, stop_reply, StopAction, StopDispatch, StopReply};
use vstd::prelude::*;

verus! {

pub fn only_current_custody_can_settle_or_retry<Lease, Reply, Retry, Error>(
    custody: Result<Lease, Error>, reply: StopReply<Reply, Retry>,
) {
    let ghost authority = custody;
    let ghost returned = reply;
    let action = stop_action(custody, reply);
    let ghost exact = match &action {
        StopAction::RefuseCustody(error) => authority == Err(*error),
        StopAction::Settle { lease, reply } => authority == Ok(*lease) && returned == StopReply::Accepted(*reply),
        StopAction::Retry { lease, error } => authority == Ok(*lease) && returned == StopReply::Failed(*error),
        StopAction::StaleFence => authority is Ok && returned is StaleFence,
        StopAction::Superseded => authority is Ok && returned is AccessRevoked,
        StopAction::AwaitingQuiescence => authority is Ok && returned is TimedOut,
    };

    let refused = stop_action::<u64, u64, u64, u64>(Err(41), StopReply::Accepted(17));
    let stale = stop_action::<u64, u64, u64, u64>(Ok(9), StopReply::StaleFence);
    let retry = stop_action::<u64, u64, u64, u64>(Ok(10), StopReply::Failed(29));
    let accepted = stop_action::<u64, u64, u64, u64>(Ok(10), StopReply::Accepted(17));
    assert(exact && stale is StaleFence); // checks stop_action_result with stop_agent_client::only_current_custody_can_settle_or_retry in fenced_timeout::stop_agent::stop_receipt_requires_fresh_custody_and_validation
    assert(refused matches StopAction::RefuseCustody(41));
    assert(retry matches StopAction::Retry { lease: 10, error: 29 });
    assert(accepted matches StopAction::Settle { lease: 10, reply: 17 });
}

pub fn no_custody_read_until_provider_completion<Reply, Retry>(observed: StopDispatch<Reply, Retry>) {
    let ghost dispatch = observed;
    let ready = stop_reply(observed);
    let ghost exact = match &ready {
        None => dispatch is CustodyLost,
        Some(result) => dispatch == StopDispatch::Reply(*result),
    };
    let lost = stop_reply::<u64, u64>(StopDispatch::CustodyLost);
    let timeout = stop_reply::<u64, u64>(StopDispatch::Reply(StopReply::TimedOut));
    let replied = stop_reply::<u64, u64>(StopDispatch::Reply(StopReply::Accepted(17)));
    assert(exact && lost is None); // checks stop_reply_result with stop_agent_client::no_custody_read_until_provider_completion in fenced_timeout::stop_agent::pending_stop_and_a_lost_watch_precede_all_post_effect_calls
    assert(timeout == Some(StopReply::TimedOut));
    assert(replied == Some(StopReply::Accepted(17)));
}

}
