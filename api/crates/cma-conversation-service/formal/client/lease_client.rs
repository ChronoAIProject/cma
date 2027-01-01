use cma_conversation_service::agent_command_worker::renew_plan::{completed_renewal, scheduled_renewal};
use vstd::prelude::*;

verus! {

pub fn cutoff_before_nominal_renewal(remaining: u128, interval: u128) {
    let result = scheduled_renewal(remaining, interval);
    let earlier = scheduled_renewal(9_999_999_999, 10_000_000_000);
    let equal = scheduled_renewal(interval, interval);
    assert(result is ConfirmedSafetyDeadline == (remaining < interval) && earlier is ConfirmedSafetyDeadline && equal is Scheduled); // checks scheduled_renewal_rule with lease_client::cutoff_before_nominal_renewal in command_lease::renewal_uses_the_earlier_deadline
}

pub fn a_late_reply_cannot_restore_a_claim(renewed: u128) {
    let late = completed_renewal(0, renewed);
    let shorter = completed_renewal(7, 6);
    let same = completed_renewal(7, 7);
    let longer = completed_renewal(7, 8);
    assert(late is Expired && shorter is Keep && same is Keep && longer is Extend); // checks completed_renewal_rule with lease_client::a_late_reply_cannot_restore_a_claim in command_lease::renewal_never_restores_an_expired_window
}

} // verus!
