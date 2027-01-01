use cma_runtime_wire::home_volume::volume_identifier_rule;
use cma_sandbox_contract::home_routing::{
    check_home_attachment_sandbox, check_home_finality_acknowledgement, check_home_provider_scopes,
    check_original_home_scope, classify_home_reservation, home_acknowledgement_matches,
    home_receipt_authority, home_receipt_matches_allocation, native_home_receipt_matches,
    scoped_home_is_native, shared_legacy_home_scope, HomeReservation,
};
use cma_sandbox_contract::home_routing::{
    home_acknowledgement_matches_rule, home_bool_has_one_answer, home_finality_acknowledgement_rule,
    home_receipt_allocation_rule, home_reservation_has_one_answer, home_reservation_rule,
    native_home_receipt_rule, native_receipt_has_one_answer, original_home_scope_has_one_answer,
    original_home_scope_rule, scoped_home_has_one_answer, scoped_home_provider_rule,
    shared_legacy_has_one_answer, shared_legacy_home_scope_rule,
};
use vstd::prelude::*;

verus! {

pub fn check_home_provider_config(local: Option<&str>, native: Option<&str>) {
    let actual = check_home_provider_scopes(local, native);
    let ghost expected = if local.is_none() && native.is_none() {
        Err("no home storage authority is configured")
    } else if local.is_some() && native.is_some() && local.unwrap()@ == native.unwrap()@ {
        Err("home storage authorities are ambiguous")
    } else {
        Ok(())
    };
    assert(actual == expected); // checks home_provider_config_rule with check_home_provider_config in boundary::decisions::home_provider_configuration_requires_distinct_scopes
}

pub fn check_scoped_home_provider() {
    let local_first = scoped_home_is_native(
        || -> (recognized: bool) ensures recognized { true },
        || -> (recognized: bool) ensures recognized { true },
    );
    assert(local_first == Some(false)); // checks scoped_home_provider_rule with check_scoped_home_provider in boundary::decisions::recorded_home_provider_checks_local_before_native

    let native_only = scoped_home_is_native(
        || -> (recognized: bool) ensures !recognized { false },
        || -> (recognized: bool) ensures recognized { true },
    );
    assert(native_only == Some(true));

    let unknown = scoped_home_is_native(
        || -> (recognized: bool) ensures !recognized { false },
        || -> (recognized: bool) ensures !recognized { false },
    );
    assert(unknown is None);
}

pub fn check_home_reservation() {
    let conflicting = classify_home_reservation(
        Some("fixture"), true,
        || -> (result: Result<bool, u8>) ensures result == Ok(false) { Ok(false) },
    );
    assert(conflicting == Ok(HomeReservation::ConflictingProvider)); // checks home_reservation_rule with check_home_reservation in boundary::decisions::home_reservation_keeps_scope_and_propagates_recorded_provider_errors

    let retained = classify_home_reservation(
        Some("fixture"), false,
        || -> (result: Result<bool, u8>) ensures result == Ok(false) { Ok(false) },
    );
    assert(retained == Ok(HomeReservation::KeepScope));

    let unresolved = classify_home_reservation(
        Some("fixture"), false,
        || -> (result: Result<bool, u8>) ensures result == Err(7u8) { Err(7) },
    );
    assert(unresolved == Err(7u8));

    let unscoped = classify_home_reservation(
        None, true,
        || -> (result: Result<bool, u8>) ensures result == Err(7u8) { Err(7) },
    );
    assert(unscoped == Ok(HomeReservation::AssignScope));
}

pub fn check_home_acknowledgement() {
    let wrong_operation = home_acknowledgement_matches(
        "observed", "expected", || -> (matches: bool) ensures matches { true },
    );
    proof {
        reveal_strlit("observed");
        reveal_strlit("expected");
    }
    assert(!wrong_operation); // checks home_acknowledgement_matches_rule with check_home_acknowledgement in boundary::decisions::home_acknowledgement_keeps_both_original_coordinates

    let wrong_original = home_acknowledgement_matches(
        "exact", "exact", || -> (matches: bool) ensures !matches { false },
    );
    assert(!wrong_original);

    let exact = home_acknowledgement_matches(
        "exact", "exact", || -> (matches: bool) ensures matches { true },
    );
    assert(exact);
}

pub fn check_shared_legacy_home_scope() {
    let missing_native = shared_legacy_home_scope(
        Some(7u8), None::<u8>, |_: u8, _: u8| -> (recognized: bool) ensures recognized { true },
    );
    assert(!missing_native); // checks shared_legacy_home_scope_rule with check_shared_legacy_home_scope in boundary::decisions::legacy_home_scope_requires_both_configured_routes

    let missing_local = shared_legacy_home_scope(
        None::<u8>, Some(9u8), |_: u8, _: u8| -> (recognized: bool) ensures recognized { true },
    );
    assert(!missing_local);

    let shared = shared_legacy_home_scope(
        Some(7u8), Some(9u8),
        |scope: u8, provider: u8| -> (recognized: bool)
        ensures recognized == (scope == 7u8 && provider == 9u8) { scope == 7u8 && provider == 9u8 },
    );
    assert(shared);

    let foreign = shared_legacy_home_scope(
        Some(7u8), Some(9u8), |_: u8, _: u8| -> (recognized: bool) ensures !recognized { false },
    );
    assert(!foreign);
}

pub fn check_original_home_scope_recognition() {
    let changed = check_original_home_scope(7u8, |seen: u8| -> (recognized: bool)
        ensures recognized == (seen == 9u8) { seen == 9u8 });
    assert(changed == Err("original home receipt conflicts with its allocation authority")); // checks original_home_scope_rule with check_original_home_scope_recognition in boundary::decisions::original_home_scope_check_passes_the_exact_receipt_scope

    let current = check_original_home_scope(7u8, |seen: u8| -> (recognized: bool)
        ensures recognized == (seen == 7u8) { seen == 7u8 });
    assert(current == Ok(()));
}

pub fn check_home_finality_acknowledgement_match() {
    let changed = check_home_finality_acknowledgement(|| -> (same: bool) ensures !same { false });
    assert(changed == Err("home absence acknowledgement belongs to another allocation")); // checks home_finality_acknowledgement_rule with check_home_finality_acknowledgement_match in boundary::decisions::home_finality_requires_the_complete_delete_acknowledgement

    let current = check_home_finality_acknowledgement(|| -> (same: bool) ensures same { true });
    assert(current == Ok(()));
}

pub fn check_home_attachment_sandbox_identity(recorded: &str, expected: &str) {
    let result = check_home_attachment_sandbox(recorded, expected);
    let ghost exact = if recorded@ != expected@ {
        Err("home storage belongs to another sandbox")
    } else {
        Ok(())
    };
    assert(result == exact); // checks home_attachment_sandbox_rule with check_home_attachment_sandbox_identity in boundary::decisions::home_attachment_requires_the_exact_sandbox_id
}

pub fn check_home_receipt_allocation(volume: &str, other: &str, valid: &str, invalid: &str)
    requires volume@ != other@, volume_identifier_rule(valid), !volume_identifier_rule(invalid),
{
    let wrong_generation = home_receipt_matches_allocation(
        volume, volume, || -> (matches: bool) ensures matches { true }, valid, invalid,
    );
    assert(!wrong_generation); // checks home_receipt_allocation_rule with check_home_receipt_allocation in boundary::decisions::home_receipt_checks_volume_then_digest_then_physical_identity
    let wrong_reference = home_receipt_matches_allocation(
        volume, volume, || -> (matches: bool) ensures matches { true }, invalid, valid,
    );
    assert(!wrong_reference);
    let wrong_digest = home_receipt_matches_allocation(
        volume, volume, || -> (matches: bool) ensures !matches { false }, valid, valid,
    );
    assert(!wrong_digest);
    let wrong_volume = home_receipt_matches_allocation(
        other, volume, || -> (matches: bool) ensures matches { true }, valid, valid,
    );
    assert(!wrong_volume);
    let exact = home_receipt_matches_allocation(
        volume, volume, || -> (matches: bool) ensures matches { true }, valid, valid,
    );
    assert(exact);
}

pub fn check_home_receipt_authority() {
    let legacy_with_origin = home_receipt_authority(false, Some(9u8));
    assert(legacy_with_origin == Err("legacy home cannot change controller ownership mode")); // checks home_receipt_authority_rule with check_home_receipt_authority in boundary::decisions::home_receipt_authority_preserves_the_original_mode
    let native_missing = home_receipt_authority(true, None::<u8>);
    assert(native_missing == Err("native home authority is missing"));
    let native_original = home_receipt_authority(true, Some(9u8));
    assert(native_original == Ok(Some(9u8)));
    let legacy = home_receipt_authority(false, None::<u8>);
    assert(legacy == Ok(None));
}

pub fn check_native_home_receipt_authority() {
    let wrong_request = native_home_receipt_matches(
        "pvc-a", "pvc-a", || -> (same: bool) ensures !same { false },
        || -> (result: Result<bool, u8>) ensures result == Err(9u8) { Err(9) },
    );
    assert(wrong_request == Ok(false)); // checks native_home_receipt_rule with check_native_home_receipt_authority in boundary::decisions::native_home_receipt_reads_reference_only_after_request_and_uid
    let failed_reference = native_home_receipt_matches(
        "pvc-a", "pvc-a", || -> (same: bool) ensures same { true },
        || -> (result: Result<bool, u8>) ensures result == Err(9u8) { Err(9) },
    );
    assert(failed_reference == Err(9u8));
}

#[verifier::prophetic]
proof fn scoped_home_is_native_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    local_recognizes: F, native_recognizes: G, one: Option<bool>, other: Option<bool>,
)
    requires
        scoped_home_has_one_answer(local_recognizes, native_recognizes),
        scoped_home_provider_rule(local_recognizes, native_recognizes, one),
        scoped_home_provider_rule(local_recognizes, native_recognizes, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn classify_home_reservation_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    scope: Option<&str>, requested_native: bool, recorded_native: F, one: Result<HomeReservation, E>, other: Result<HomeReservation, E>,
)
    requires
        home_reservation_has_one_answer(scope, recorded_native),
        home_reservation_rule(scope, requested_native, recorded_native, one),
        home_reservation_rule(scope, requested_native, recorded_native, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn home_acknowledgement_matches_has_one_answer<F: FnOnce() -> bool>(
    recorded_operation: &str, expected_operation: &str, same_original: F, one: bool, other: bool,
)
    requires
        home_bool_has_one_answer(same_original),
        home_acknowledgement_matches_rule(recorded_operation, expected_operation, same_original, one),
        home_acknowledgement_matches_rule(recorded_operation, expected_operation, same_original, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn shared_legacy_home_scope_has_one_answer<S, N, F: FnOnce(S, N) -> bool>(
    local: Option<S>, native: Option<N>, recognize: F, one: bool, other: bool,
)
    requires
        shared_legacy_has_one_answer(local, native, recognize),
        shared_legacy_home_scope_rule(local, native, recognize, one),
        shared_legacy_home_scope_rule(local, native, recognize, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn check_original_home_scope_has_one_answer<S, F: FnOnce(S) -> bool>(
    scope: S, recognizes: F, one: Result<(), &'static str>, other: Result<(), &'static str>,
)
    requires
        original_home_scope_has_one_answer(scope, recognizes),
        original_home_scope_rule(scope, recognizes, one),
        original_home_scope_rule(scope, recognizes, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn check_home_finality_acknowledgement_has_one_answer<F: FnOnce() -> bool>(
    same_delete: F, one: Result<(), &'static str>, other: Result<(), &'static str>,
)
    requires
        home_bool_has_one_answer(same_delete),
        home_finality_acknowledgement_rule(same_delete, one),
        home_finality_acknowledgement_rule(same_delete, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn home_receipt_matches_allocation_has_one_answer<F: FnOnce() -> bool>(
    recorded_volume: &str, expected_volume: &str, digest_matches: F, reference: &str, generation: &str, one: bool, other: bool,
)
    requires
        recorded_volume@ == expected_volume@ ==> home_bool_has_one_answer(digest_matches),
        home_receipt_allocation_rule(recorded_volume, expected_volume, digest_matches, reference, generation, one),
        home_receipt_allocation_rule(recorded_volume, expected_volume, digest_matches, reference, generation, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn native_home_receipt_matches_has_one_answer<E, F: FnOnce() -> bool, G: FnOnce() -> Result<bool, E>>(
    recorded_uid: &str, receipt_uid: &str, same_request: F, same_reference: G, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        native_receipt_has_one_answer(recorded_uid, receipt_uid, same_request, same_reference),
        native_home_receipt_rule(recorded_uid, receipt_uid, same_request, same_reference, one),
        native_home_receipt_rule(recorded_uid, receipt_uid, same_request, same_reference, other),
    ensures
        one == other,
{
}

}
