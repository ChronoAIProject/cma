#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[path = "../src/auth/owner_renewal_rules.rs"]
mod owner_renewal_rules;

use owner_renewal_rules::renewal_scope_covers;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_renewal_authority(
    approved_ms: i64,
    present: bool,
    disabled: Option<i64>,
    recorded: Option<Option<u128>>,
    grant: Option<(u128, u64)>,
) {
    use owner_renewal_rules::{may_renew_approved_scope};
    let allowed = may_renew_approved_scope(approved_ms, present, disabled, recorded, grant);
    assert(!present || grant.is_none() || disabled == Some(approved_ms) ==> !allowed);
    let widened = may_renew_approved_scope(100, true, None, Some(Some(42)), Some((42, 101)));
    let replaced = may_renew_approved_scope(100, true, None, Some(Some(42)), Some((43, 99)));
    let legacy = may_renew_approved_scope(100, true, None, None, Some((42, 100)));
    let legacy_newer = may_renew_approved_scope(100, true, None, None, Some((42, 101)));
    let disabled = may_renew_approved_scope(100, false, None, Some(Some(42)), Some((42, 99)));
    let unobserved = may_renew_approved_scope(100, true, None, Some(None), Some((42, 99)));
    let withdrawn = may_renew_approved_scope(100, true, None, Some(Some(42)), None);
    assert(widened && !replaced && legacy && !legacy_newer && !disabled && !withdrawn && !unobserved); // checks renewal_allowed with check_sandbox_renewal_authority in owner_renewal::owner_renewal_authority_is_bound_to_current_account_and_consent
}

pub fn check_sandbox_approval_route() {
    use owner_renewal_rules::{approval_bearer_route, ApprovalBearerRoute};
    let api_bytes = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':', b'X'];
    let personal_bytes = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':', b'X'];
    let api = api_bytes.as_slice();
    let personal = personal_bytes.as_slice();
    let ordinary = approval_bearer_route(Some(personal), None, 100, 1, 1, false, false);
    let historical = approval_bearer_route(None, None, 100, 1, 1, false, false);
    let invalid = approval_bearer_route(Some(api), Some(100), 101, 2, 1, false, false);
    let live = approval_bearer_route(Some(api), Some(100), 99, 1, 1, false, false);
    let boundary = approval_bearer_route(Some(api), Some(100), 100, 1, 1, false, false);
    let passed = approval_bearer_route(Some(api), Some(100), 101, 1, 1, false, false);
    assert(ordinary == ApprovalBearerRoute::Ordinary && historical == ApprovalBearerRoute::Ordinary);
    assert(invalid == ApprovalBearerRoute::Refused && live == ApprovalBearerRoute::Live);
    assert(boundary == ApprovalBearerRoute::Boundary && passed == ApprovalBearerRoute::Expired); // checks approval_expiry_result with check_sandbox_approval_route in owner_renewal::owner_approval_expiry_is_exclusive
}

pub fn check_renewal_retry_scope(generation: i64, floor: i64, held_generation: i64, held_floor: i64) {
    use owner_renewal_rules::renewal_scope_matches;
    let matches = renewal_scope_matches((held_generation, held_floor), (generation, floor));
    let exact = renewal_scope_matches((1, 2), (1, 2));
    let new_floor = renewal_scope_matches((1, 2), (1, 3));
    let new_generation = renewal_scope_matches((1, 2), (2, 2));
    assert(exact && !new_floor && !new_generation); // checks renewal_scope_match_result with check_renewal_retry_scope in owner_renewal::hold_matches_only_its_original_generation_and_scope
    assert(matches == (generation == held_generation && floor == held_floor));
}

pub fn check_renewal_wake(claim_revision: i64, owner_revision: i64) {
    use owner_renewal_rules::renewal_wake_is_current;
    let current = renewal_wake_is_current(claim_revision, owner_revision);
    let original = renewal_wake_is_current(0, 0);
    let woken = renewal_wake_is_current(0, 1);
    assert(original && !woken); // checks renewal_wake_result with check_renewal_wake in owner_renewal::an_owner_wake_invalidates_an_earlier_retry_claim
    assert(current == (claim_revision == owner_revision));
}

pub fn check_renewal_notice() {
    use owner_renewal_rules::renewal_notice_due;
    let early = renewal_notice_due(true, false, Some(604_801), 0);
    let due = renewal_notice_due(true, false, Some(604_800), 0);
    let scope_change = renewal_notice_due(true, true, Some(604_801), 0);
    let quiet = renewal_notice_due(false, true, Some(604_800), 0);
    assert(!early && due && scope_change && !quiet); // checks renewal_notice_result with check_renewal_notice in owner_renewal::renewal_notice_has_a_seven_day_boundary_and_scope_override
}

pub fn check_renewal_hold() {
    use owner_renewal_rules::next_renewal_hold;
    let first = next_renewal_hold(None, false, 10);
    let second = next_renewal_hold(Some((1, false)), true, 20);
    let third = next_renewal_hold(Some((2, true)), false, 30);
    let fourth = next_renewal_hold(Some((3, true)), true, 40);
    assert(first.retry_at_ms == 60_010 && second.retry_at_ms == 120_020 && third.retry_at_ms == 300_030 && fourth.retry_at_ms == 900_040); // checks renewal_hold_result with check_renewal_hold in owner_renewal::hold_delays_grow_and_notification_is_emitted_once
    assert(first.failures == 1 && !first.notice && !first.append_notice);
    assert(second.failures == 2 && second.notice && second.append_notice);
    assert(third.failures == 3 && third.notice && !third.append_notice);
    assert(fourth.failures == 4 && fourth.notice && !fourth.append_notice);
}

fn coverage_client(required: &[String], allowed: &[String]) {
    let universal = renewal_scope_covers(true, required, allowed);
    assert(universal);
    let checked = renewal_scope_covers(false, required, allowed);
    if checked {
        proof {
            assert(owner_renewal_rules::covered_prefix(required@, allowed@, required@.len() as int));
            assert forall |i: int| 0 <= i < required@.len() implies
                { let required_id = #[trigger] required@[i];
                exists |j: int| 0 <= j < allowed@.len()
                    && (#[trigger] allowed@[j])@ == required_id@ }
            by {
                assert(owner_renewal_rules::service_is_covered(required@[i], allowed@));
            }
            if allowed@.len() == 0 && required@.len() > 0 {
                assert(owner_renewal_rules::service_is_covered(required@[0], allowed@));
                assert(false);
            }
        }
    }
}

fn main() {}

}
