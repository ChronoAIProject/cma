use cma_conversation_service::agent_command_worker::lease_attempt::{
    lease_attempt_budget, lease_reply_action, lease_retry_warning, LeaseReply, LeaseReplyAction,
    LeaseTransientReason,
};
use vstd::prelude::*;

verus! {

pub fn check_lease_attempt_budget() {
    let exhausted = lease_attempt_budget(0, 5);
    let clipped = lease_attempt_budget(4, 5);
    let equal = lease_attempt_budget(5, 5);
    let ordinary = lease_attempt_budget(12, 5);
    assert(exhausted is Expired && clipped is Remaining && equal is Configured && ordinary is Configured); // checks lease_attempt_budget_rule with lease_attempt_client::check_lease_attempt_budget in lease_attempt::renew_only_inside_the_confirmed_window
}

pub fn check_lease_reply_action(error: u64) {
    let confirmed = lease_reply_action(LeaseReply::<u64>::Confirmed, 7);
    let timeout = lease_reply_action(LeaseReply::<u64>::Transient(LeaseTransientReason::Timeout), 0);
    let unavailable = lease_reply_action(LeaseReply::<u64>::Transient(LeaseTransientReason::Unavailable), u32::MAX);
    let refused = lease_reply_action(LeaseReply::Refused(error), 8);
    assert(confirmed is ReadConfirmedClock && timeout == (LeaseReplyAction::Retry { reason: LeaseTransientReason::Timeout, failures: 1 }) && unavailable == (LeaseReplyAction::Retry { reason: LeaseTransientReason::Unavailable, failures: u32::MAX }) && refused == LeaseReplyAction::Abort(error)); // checks lease_reply_action_rule with lease_attempt_client::check_lease_reply_action in lease_attempt::only_transient_replies_retry_and_retain_reason_and_count
}

pub fn check_lease_retry_warning() {
    let before = lease_retry_warning(0);
    let first = lease_retry_warning(1);
    let next = lease_retry_warning(2);
    assert(!before && first && !next); // checks lease_retry_warning_rule with lease_attempt_client::check_lease_retry_warning in lease_attempt::warn_only_for_the_first_failure
}

}
