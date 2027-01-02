use cma_core_store::sandbox_transactions::lost_create_rules::*;
use cma_core_store::sandbox_transactions::operation_claim_rules::LostIssuance;
use vstd::prelude::*;

verus! {

pub fn only_an_unissued_managed_sandbox_is_a_parent(sandbox: &str, other: &str)
    requires sandbox@ != other@,
{
    let parent = LostCreateParent { sandbox, managed: true, next_generation: Some(1), current: false, pending: false };
    let kept = lost_create_parent(sandbox, Some((parent, 7u8)));
    let missing = lost_create_parent::<u8>(sandbox, None);
    let foreign = lost_create_parent(other, Some((parent, 7u8)));
    let own = lost_create_parent(sandbox, Some((LostCreateParent { managed: false, ..parent }, 7u8)));
    let later = lost_create_parent(sandbox, Some((LostCreateParent { next_generation: Some(2), ..parent }, 7u8)));
    let issued = lost_create_parent(sandbox, Some((LostCreateParent { current: true, ..parent }, 7u8)));
    let pending = lost_create_parent(sandbox, Some((LostCreateParent { pending: true, ..parent }, 7u8)));
    assert(kept == Some(7u8) && missing is None && foreign is None && own is None && later is None && issued is None && pending is None); // checks lost_create_parent_rule with lost_create_rules_client::only_an_unissued_managed_sandbox_is_a_parent in lost_create_rules::only_the_unissued_sandbox_of_the_create_is_admitted
}

pub fn a_successor_ends_only_another_holders_dispatch(sandbox: &str, owner: &str, request_key: &str, member: &str, holder: &str, provider: &str, digest: &str)
    requires member@ != holder@, holder@.len() > 0, member@.len() > 0,
{
    let create = LostCreate { sandbox, owner, request_key, member, origin_fence: 4, fence: 6, lost: LostIssuance::Predecessor };
    let intent = LostIntent { sandbox, owner, request_key, generation: 1, fence: 4, holder, unknown: true, request: Some((provider, digest)) };
    let ended = lost_create_intent(create, Some(intent));
    let missing = lost_create_intent(create, None);
    let answered = lost_create_intent(create, Some(LostIntent { unknown: false, ..intent }));
    let unrecorded = lost_create_intent(create, Some(LostIntent { request: None, ..intent }));
    let own = lost_create_intent(create, Some(LostIntent { holder: member, ..intent }));
    let settled = lost_create_intent(LostCreate { lost: LostIssuance::Settled, ..create }, Some(LostIntent { holder: member, ..intent }));
    let same_fence = lost_create_intent(LostCreate { fence: 4, ..create }, Some(intent));
    let later = lost_create_intent(create, Some(LostIntent { generation: 2, ..intent }));
    assert(ended == Some(LostRequest { holder, provider, digest }) && missing is None && answered is None && unrecorded is None && own is None && settled is Some && same_fence is None && later is None); // checks lost_create_intent_rule with lost_create_rules_client::a_successor_ends_only_another_holders_dispatch in lost_create_rules::an_intent_must_be_the_unanswered_request_of_the_create
}

pub fn a_driver_error_and_an_unreadable_guard_are_reported() {
    let row = guard_read::<u8, u8>(Ok(3));
    let driver = guard_read::<u8, u8>(Err(GuardReadError::Driver(4)));
    let missing = guard_read::<u8, u8>(Err(GuardReadError::Missing));
    let stale = guard_read::<u8, u8>(Err(GuardReadError::StaleFence));
    let invalid = guard_read::<u8, u8>(Err(GuardReadError::Invalid));
    assert(row == GuardRead::<u8, u8>::Row(3) && driver == GuardRead::<u8, u8>::Driver(4) && missing is Superseded && stale is Superseded && invalid is Malformed); // checks lost_create_guard_read_rule with lost_create_rules_client::a_driver_error_and_an_unreadable_guard_are_reported in lost_create_rules::a_guard_read_reports_only_a_driver_error
}

pub fn the_row_names_the_guard(expected: &str, other: &str)
    requires expected@ != other@,
{
    let named = lost_create_guard(expected, Some(expected));
    let foreign = lost_create_guard(expected, Some(other));
    let missing = lost_create_guard(expected, None);
    assert(named && !foreign && !missing); // checks lost_create_guard_rule with lost_create_rules_client::the_row_names_the_guard in lost_create_rules::the_sandbox_names_its_exact_guard
}

pub fn a_pending_guard_holds_the_request(provider: &str, digest: &str, other: &str, closed: &str)
    requires digest@ != other@, closed@ != "guard_pending"@,
{
    let request = LostRequest { holder: closed, provider, digest };
    let held = lost_create_pending(Some("guard_pending"), false, Some((provider, digest)), request);
    let resolved = lost_create_pending(Some("guard_pending"), true, Some((provider, digest)), request);
    let ended = lost_create_pending(Some(closed), false, Some((provider, digest)), request);
    let changed = lost_create_pending(Some("guard_pending"), false, Some((provider, other)), request);
    let missing = lost_create_pending(Some("guard_pending"), false, None, request);
    assert(held && !resolved && !ended && !changed && !missing); // checks lost_create_pending_rule with lost_create_rules_client::a_pending_guard_holds_the_request in lost_create_rules::a_guard_must_be_pending_with_the_same_request
}

pub fn the_guard_names_the_holder(sandbox: &str, owner: &str, request_key: &str, member: &str, holder: &str)
    requires member@ != holder@, holder@.len() > 0, member@.len() > 0,
{
    let create = LostCreate { sandbox, owner, request_key, member, origin_fence: 4, fence: 6, lost: LostIssuance::Predecessor };
    let request = LostRequest { holder, provider: owner, digest: owner };
    let proved = lost_create_issuer(create, request, Some(holder), Some(5));
    let current = lost_create_issuer(create, request, Some(holder), Some(6));
    let older = lost_create_issuer(create, request, Some(holder), Some(3));
    let negative = lost_create_issuer(create, request, Some(holder), Some(-1));
    let other = lost_create_issuer(create, request, Some(member), Some(5));
    let own = lost_create_issuer(create, LostRequest { holder: member, ..request }, Some(member), Some(5));
    let settled = lost_create_issuer(LostCreate { lost: LostIssuance::Settled, ..create }, LostRequest { holder: member, ..request }, Some(member), Some(6));
    let missing = lost_create_issuer(create, request, None, Some(5));
    assert(proved && !current && !older && !negative && !other && !own && settled && !missing); // checks lost_create_issuer_rule with lost_create_rules_client::the_guard_names_the_holder in lost_create_rules::the_guard_must_name_the_holder_under_a_fence_of_the_create
}

pub fn a_stored_credential_keeps_the_create() {
    let absent = lost_create_unissued(false);
    let stored = lost_create_unissued(true);
    assert(absent && !stored); // checks lost_create_unissued_rule with lost_create_rules_client::a_stored_credential_keeps_the_create in lost_create_rules::a_guard_read_reports_only_a_driver_error
}

}
