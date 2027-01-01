use cma_sandbox_contract::home_finality::validation::{
    check_home_absence, check_home_delete, check_home_provision, matches_home_original,
};
use cma_sandbox_contract::home_finality::validation::{home_original_has_one_answer, home_original_match_rule};
use vstd::prelude::*;

verus! {

pub fn check_home_provision_fields() {
    proof { reveal_strlit(""); }
    let wrong_scope = check_home_provision("recorded", Some("other"), "", "", "");
    assert(wrong_scope == Err("home creation receipt has another provider scope")); // checks home_provision_fields_rule with home_receipts_client::check_home_provision_fields in home_receipts::home_receipts_keep_original_order_and_wire_shape
    let bad_fields = check_home_provision("recorded", None, "", "", "");
    assert(bad_fields == Err("original home creation acknowledgement is invalid"));
}

pub fn check_home_delete_fields() {
    proof { reveal_strlit(""); }
    let invalid = check_home_delete("", "original-rv", "");
    assert(invalid == Err("home delete acknowledgement is invalid")); // checks home_delete_fields_rule with home_receipts_client::check_home_delete_fields in home_receipts::home_receipts_keep_original_order_and_wire_shape
}

pub fn check_home_absence_fields() {
    let original = check_home_absence("exact-observation", "exact-observation");
    assert(original == Ok(())); // checks home_absence_fields_rule with home_receipts_client::check_home_absence_fields in home_receipts::home_receipts_keep_original_order_and_wire_shape
    let different = check_home_absence("exact-observation", "other-observation");
    assert(different == Err("home claim absence observation does not match its original acknowledgement"));
}

pub fn check_home_original_match() {
    let native = matches_home_original(true, "original", "original", true, Some("scope"), "scope",
        || -> (result: bool) ensures result { true });
    assert(!native); // checks home_original_match_rule with home_receipts_client::check_home_original_match in home_receipts::home_receipts_keep_original_order_and_wire_shape
    let exact = matches_home_original(true, "original", "original", false, Some("scope"), "scope",
        || -> (result: bool) ensures result { true });
    assert(exact);
    let other_request = matches_home_original(true, "original", "original", false, Some("scope"), "scope",
        || -> (result: bool) ensures !result { false });
    assert(!other_request);
}

#[verifier::prophetic]
proof fn matches_home_original_has_one_answer<F: FnOnce() -> bool>(
    validated: bool, recorded_operation: &str, requested_operation: &str, native_authority: bool, requested_scope: Option<&str>, recorded_scope: &str, compare_request: F, one: bool, other: bool,
)
    requires
        home_original_has_one_answer(validated, recorded_operation, requested_operation, compare_request),
        home_original_match_rule(
        validated, recorded_operation, requested_operation, native_authority, requested_scope,
        recorded_scope, compare_request, one,
    ),
        home_original_match_rule(
        validated, recorded_operation, requested_operation, native_authority, requested_scope,
        recorded_scope, compare_request, other,
    ),
    ensures
        one == other,
{
}

}
