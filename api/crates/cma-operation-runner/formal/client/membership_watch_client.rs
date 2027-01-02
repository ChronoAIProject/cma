use cma_operation_runner::ownership::{membership_watch_state, sorted_membership_ids_repeat, watch_routing_member};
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

pub fn check_sorted_membership_ids_repeat(first: &str, last: &str)
    requires first@ != last@,
{
    let mut repeated = Vec::new();
    repeated.push("peer");
    repeated.push("peer");
    let repeated_ids = repeated.as_slice();
    assert(repeated_ids@.len() == 2);
    assert(repeated_ids@[1]@ == repeated_ids@[0]@);
    assert(exists |i: int| 1 <= i < repeated_ids@.len()
        && #[trigger] repeated_ids@[i]@ == repeated_ids@[i - 1]@);
    let duplicate = sorted_membership_ids_repeat(repeated_ids);
    assert(duplicate); // checks sorted_membership_ids_repeat_result with check_sorted_membership_ids_repeat in membership_watch::sorted_membership_ids_detect_repeated_identity
    let different = sorted_membership_ids_repeat(&[first, last]);
    assert(!different);
    let single = sorted_membership_ids_repeat(&[""]);
    assert(!single);
}

}
