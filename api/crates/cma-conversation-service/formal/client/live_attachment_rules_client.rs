use cma_conversation_service::live_attachment_rules::*;
use vstd::prelude::*;

verus! {

pub fn successor_requires_the_original_identity_and_new_epoch() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let original = ("a", 9, 4);
    let newer = ("a", 10, 4);
    let foreign = successor_admission(original, ("b", 10, 4), Some(true), Some(true));
    let same_epoch = successor_admission(original, original, Some(true), Some(true));
    let other_protocol = successor_admission(original, ("a", 10, 5), Some(true), Some(true));
    let observe_authority = successor_admission(original, newer, None, Some(true));
    let stale_authority = successor_admission(original, newer, Some(false), Some(true));
    let observe_coordinator = successor_admission(original, newer, Some(true), None);
    let not_ready = successor_admission(original, newer, Some(true), Some(false));
    let replace = successor_admission(original, newer, Some(true), Some(true));
    assert(foreign is Refuse && same_epoch is Refuse && other_protocol is Refuse && observe_authority is ObserveAuthority && stale_authority is Refuse && observe_coordinator is ObserveCoordinator && not_ready is Refuse && replace is Replace); // checks successor_admission_rule with live_attachment_rules_client::successor_requires_the_original_identity_and_new_epoch in live_attachment_rules::successor_requires_the_original_identity_and_new_epoch
}

pub fn attachment_owner_requires_both_live_observations() {
    let stale = attachment_online(false, Some(true));
    let not_ready = attachment_online(true, Some(false));
    let absent = attachment_online(true, None);
    let ready = attachment_online(true, Some(true));
    assert(!stale && !not_ready && !absent && ready); // checks attachment_online_rule with live_attachment_rules_client::attachment_owner_requires_both_live_observations in live_attachment_rules::attachment_owner_requires_both_live_observations
}

pub fn only_a_live_window_allows_revalidation() {
    let missing = attachment_lease_check(None, Some(true), Some(true));
    let equal = attachment_lease_check(Some(0), Some(true), Some(true));
    let need_authority = attachment_lease_check(Some(1), None, Some(true));
    let stale_authority = attachment_lease_check(Some(1), Some(false), Some(true));
    let need_coordinator = attachment_lease_check(Some(1), Some(true), None);
    let not_ready = attachment_lease_check(Some(1), Some(true), Some(false));
    let confirmed = attachment_lease_check(Some(1), Some(true), Some(true));
    assert(missing is Refuse && equal is Refuse && need_authority is ObserveAuthority && stale_authority is Refuse && need_coordinator is ObserveCoordinator && not_ready is Refuse && confirmed is Confirm); // checks attachment_lease_check_rule with live_attachment_rules_client::only_a_live_window_allows_revalidation in live_attachment_rules::only_a_live_window_allows_revalidation
}

}
