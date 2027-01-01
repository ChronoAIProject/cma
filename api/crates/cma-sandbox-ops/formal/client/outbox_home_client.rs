use cma_sandbox_ops::outbox_home_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_migrated_home_runtime_rule() {
    let original = migrated_home_runtime(("name", "uid"), Some(("name", "uid")), None, 3);
    assert(original);
    let invalid = migrated_home_runtime(("name", "uid"), Some(("name", "uid")), Some(None), 3);
    assert(!invalid);
    let changed = migrated_home_runtime(("name", "uid"), Some(("name", "replacement")), Some(Some(3)), 3);
    assert(!changed); // checks migrated_home_runtime_rule with outbox_home_client::check_migrated_home_runtime_rule in outbox_home::migrated_home_runtime_rule
}

pub fn check_migrated_home_reservation_rule(recorded: Option<u64>, generation: u64) {
    let same_operation = migrated_home_reservation("admitted", Some("admitted"), recorded, generation);
    assert(same_operation ==> recorded == Some(generation));
    let original = migrated_home_reservation("admitted", Some("admitted"), Some(2), 2);
    assert(original);
    let changed = migrated_home_reservation("admitted", Some("other"), Some(2), 2);
    assert(!changed); // checks migrated_home_reservation_rule with outbox_home_client::check_migrated_home_reservation_rule in outbox_home::migrated_home_reservation_rule
}

pub fn check_confirmed_home_allocation_rule() {
    let original = confirmed_home_allocation("name", "uid", Some("name"), "uid");
    assert(original);
    let changed = confirmed_home_allocation("name", "uid", Some("name"), "other");
    assert(!changed); // checks confirmed_home_allocation_rule with outbox_home_client::check_confirmed_home_allocation_rule in outbox_home::confirmed_home_allocation_rule
}

pub fn check_home_dispatch_fence_rule(dispatch: (u64, &str), origin: (u64, &str), generation: u64) {
    let result = home_dispatch_fence(dispatch, origin, generation);
    assert(result ==> 0 < dispatch.0 <= origin.0 && generation > 0);
    let prior = home_dispatch_fence((1, "create"), (2, "retire"), 3);
    assert(prior);
    let exact = home_dispatch_fence((2, "retire"), (2, "retire"), 3);
    assert(exact);
    let conflicting = home_dispatch_fence((2, "create"), (2, "retire"), 3);
    assert(!conflicting && (result && dispatch.0 == origin.0 ==> dispatch.1@ == origin.1@)); // checks home_dispatch_fence_rule with outbox_home_client::check_home_dispatch_fence_rule in outbox_home::home_dispatch_fence_rule
}

pub fn check_home_evidence_id_size_rule(last: &str, first_refused: &str)
    requires last.spec_bytes().len() == 256, first_refused.spec_bytes().len() == 257,
{
    let fits = home_evidence_id_fits(last);
    assert(fits);
    let fits = home_evidence_id_fits(first_refused);
    assert(!fits); // checks home_evidence_id_size_rule with outbox_home_client::check_home_evidence_id_size_rule in outbox_home::home_evidence_id_utf8_byte_limit
}

pub fn check_home_finality_count_rule(targets: usize, evidence: usize) {
    let actual = home_finality_count_matches(targets, evidence);
    let pair = home_finality_count_matches(2, 2);
    let empty = home_finality_count_matches(0, 0);
    let missing = home_finality_count_matches(2, 1);
    let extra = home_finality_count_matches(2, 3);
    assert((actual <==> (targets > 0 && targets == evidence)) && pair && !empty && !missing && !extra); // checks home_finality_count_rule with outbox_home_client::check_home_finality_count_rule in outbox_home::home_group_requires_one_record_per_target
}

pub fn check_home_finality_evidence_rule(
    kind: HomeTargetKind, dispatched: Option<u64>, reservation: Option<u64>,
) {
    let evidence = home_finality_evidence(kind, dispatched, reservation);
    let misplaced = home_finality_evidence(HomeTargetKind::Confirmed, None::<u64>, Some(5u64));
    let exact = home_finality_evidence(HomeTargetKind::Dispatched, Some(3u64), None::<u64>);
    let ghost expected = match (kind, dispatched, reservation) {
        (HomeTargetKind::Confirmed, None, None) => HomeFinalityEvidence::Confirmed,
        (HomeTargetKind::Dispatched, Some(receipt), None) => HomeFinalityEvidence::Dispatched(receipt),
        (HomeTargetKind::Reservation, None, Some(receipt)) => HomeFinalityEvidence::Reservation(receipt),
        _ => HomeFinalityEvidence::Invalid,
    };
    assert(evidence == expected && misplaced == HomeFinalityEvidence::Invalid && exact == HomeFinalityEvidence::Dispatched(3)); // checks home_finality_evidence_rule with outbox_home_client::check_home_finality_evidence_rule in outbox_home::home_group_keeps_the_exact_specialized_receipt
}

pub fn check_home_dispatch_authority_rule() {
    let original = home_dispatch_authority(true, true, true);
    assert(original);
    let foreign_scope = home_dispatch_authority(true, true, false);
    assert(!foreign_scope); // checks home_dispatch_authority_rule with outbox_home_client::check_home_dispatch_authority_rule in outbox_home::home_dispatch_authority_rule
}

pub fn check_home_delete_ack_rule(valid: bool, original_matches: bool, operation: &str, key: &str) {
    let receipt = home_delete_ack(valid, original_matches, operation, key);
    let original = home_delete_ack(true, true, "debt-a", "debt-a");
    assert(original);
    let foreign_debt = home_delete_ack(true, true, "debt-b", "debt-a");
    assert(!foreign_debt && (receipt ==> valid && original_matches && operation@ == key@)); // checks home_delete_ack_rule with outbox_home_client::check_home_delete_ack_rule in outbox_home::home_delete_ack_rule
}

pub fn check_home_delete_finality_rule() {
    let finality = home_delete_finality(true, true);
    assert(finality);
    let foreign_ack = home_delete_finality(true, false);
    assert(!foreign_ack); // checks home_delete_finality_rule with outbox_home_client::check_home_delete_finality_rule in outbox_home::home_delete_finality_rule
}


pub fn check_dispatched_home_route_rule(home: u64) {
    let forbidden = dispatched_home_route(DispatchedHomeTarget::<u64, u64>::Confirmed(home), false);
    assert(forbidden == DispatchedHomeRoute::Refuse); // checks dispatched_home_route_rule with outbox_home_client::check_dispatched_home_route_rule in outbox_home::dispatched_home_preserves_the_original_target_and_acknowledgment
    let failed = dispatched_home_route(DispatchedHomeTarget::<u64, u64>::Confirmed(home), true);
    assert(failed == DispatchedHomeRoute::ReadFailedCreate(home));
    let direct = dispatched_home_route(DispatchedHomeTarget::<u64, u64>::Dispatched(home), false);
    assert(direct == DispatchedHomeRoute::Known(home));
    let reservation = dispatched_home_route(DispatchedHomeTarget::<u64, u64>::Reservation, true);
    assert(reservation == DispatchedHomeRoute::Refuse);
}

pub fn check_home_delete_dispatch_rule(original: u64) {
    let retained = home_delete_dispatch(Some(original));
    assert(retained == HomeDeleteDispatch::Reuse(original)); // checks home_delete_dispatch_rule with outbox_home_client::check_home_delete_dispatch_rule in outbox_home::dispatched_home_preserves_the_original_target_and_acknowledgment
    let missing = home_delete_dispatch(None::<u64>);
    assert(missing == HomeDeleteDispatch::RequestAndCheckpoint);
}
}
