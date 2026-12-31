use cma_operation_runner::ownership::{membership_watch_state, watch_routing_member};
use cma_sandbox_domain::ownership::Member;
use vstd::prelude::*;

verus! {

pub fn check_membership_watch_state() {
    let expired = membership_watch_state(Some(0));
    assert(expired is Expired); // checks membership_watch_state_result with check_membership_watch_state in membership_watch::watch_distinguishes_missing_expired_and_live
    let live = membership_watch_state(Some(1));
    let missing = membership_watch_state(None);
    assert(live is Live && missing is Unavailable);
}

pub fn check_watch_routing_member(member: &Member)
    requires member.expires_at_ms == 7 && !member.draining,
{
    let equality = watch_routing_member(member, 7);
    assert(!equality); // checks watch_routing_member_result with check_watch_routing_member in membership_watch::eligibility_requires_a_live_nondraining_member
    let live = watch_routing_member(member, 6);
    assert(live);
}

}
