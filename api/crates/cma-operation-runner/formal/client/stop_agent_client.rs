use cma_operation_runner::fenced_timeout::stop_agent_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_stop_reply() {
    let observed = stop_reply(StopDispatch::<u8, u8>::Reply(StopReply::Accepted(19)));
    assert(observed == Some(StopReply::Accepted(19))); // checks stop_reply_result with stop_agent_client::check_stop_reply in fenced_timeout::stop_agent::stop_reply_preserves_the_timed_provider_result
    let result_1 = stop_reply(StopDispatch::<u8, u8>::CustodyLost);
    assert(result_1 is None);
    let result_2 = stop_reply(StopDispatch::<u8, u8>::Reply(StopReply::TimedOut));
    assert(result_2 == Some(StopReply::TimedOut));
}

pub fn check_stop_action() {
    let failure = stop_action(Err::<u8, u8>(31), StopReply::<u8, u8>::StaleFence);
    assert(failure == StopAction::RefuseCustody(31)); // checks stop_action_result with stop_agent_client::check_stop_action in fenced_timeout::stop_agent::stop_receipt_requires_fresh_custody_and_validation
    let accepted = stop_action(Ok::<u8, u8>(17), StopReply::<u8, u8>::Accepted(19));
    assert(accepted == StopAction::Validate { lease: 17, reply: 19 });
    let retry = stop_action(Ok::<u8, u8>(17), StopReply::<u8, u8>::Failed(21));
    assert(retry == StopAction::Retry { lease: 17, error: 21 });
    let stale = stop_action(Ok::<u8, u8>(17), StopReply::<u8, u8>::StaleFence);
    assert(stale is StaleFence);
    let result_3 = stop_action(Ok::<u8, u8>(17), StopReply::<u8, u8>::AccessRevoked);
    assert(result_3 is Superseded);
    let result_4 = stop_action(Ok::<u8, u8>(17), StopReply::<u8, u8>::TimedOut);
    assert(result_4 is AwaitingQuiescence);
}

pub fn check_stop_wait() {
    let at_deadline = stop_wait_ms(true, 45_000, 45_000, 45_012);
    assert(at_deadline == Some(12)); // checks stop_wait_result with stop_agent_client::check_stop_wait in fenced_timeout::stop_agent::stop_deadline_equality_uses_renewed_custody
    let result_5 = stop_wait_ms(true, 44_999, 45_000, 45_012);
    assert(result_5 == Some(1));
    let result_6 = stop_wait_ms(false, 44_999, 45_000, 45_012);
    assert(result_6 == Some(13));
    let result_7 = stop_wait_ms(true, 45_012, 45_000, 45_012);
    assert(result_7 is None);
    let result_8 = stop_wait_ms(false, i64::MIN, 0, i64::MAX);
    assert(result_8 == Some(i64::MAX as u64));
}

pub fn check_stop_validation() {
    let refused = stop_validation(17u8, Err::<u8, u8>(31));
    assert(refused == StopContinuation::Refuse(31)); // checks stop_validation_result with stop_agent_client::check_stop_validation in fenced_timeout::stop_agent::stop_receipt_requires_fresh_custody_and_validation
    let accepted = stop_validation(17u8, Ok::<u8, u8>(19));
    assert(accepted == StopContinuation::Settle { lease: 17, receipt: 19 });
}

}
