use cma::store::account_erasure::retirement_deferral::purge_rules::retired_claim_deadline;
use cma::store::account_erasure::retirement_deferral::purge_rules::{purge_deadline_due, purge_is_admitted, purge_next, unknown_purge_action, PurgeOutcome};
use vstd::prelude::*;

verus! {
fn only_unsealed_retirement_waits_for_the_credential_check() {
    let sealed = purge_next(true, None);
    let unread = purge_next(false, None);
    let blocked = purge_next(false, Some(true));
    let clear = purge_next(false, Some(false));
    assert(sealed is Qualify && unread is ReadCredentials && blocked is Block && clear is Qualify); // checks erasure_purge_next_rule with only_unsealed_retirement_waits_for_the_credential_check in store::account_erasure::retirement_deferral::purge_rules_tests::only_unsealed_rows_require_a_credential_observation
}

fn a_decoded_deadline_is_due_from_its_exact_instant() {
    let equal = purge_deadline_due(Some(-10), Some(-10));
    let too_soon = purge_deadline_due(Some(200), Some(199));
    let missing = purge_deadline_due(None, Some(200));
    let unread = purge_deadline_due(Some(200), None);
    assert(equal && !too_soon && !missing && !unread); // checks erasure_purge_deadline_rule with a_decoded_deadline_is_due_from_its_exact_instant in store::account_erasure::retirement_deferral::purge_rules_tests::purge_compares_decoded_instants
}

fn each_admission_prerequisite_is_required() {
    let exact = purge_is_admitted(9, 9, true, true, true);
    let foreign = purge_is_admitted(10, 9, true, true, true);
    let open = purge_is_admitted(9, 9, false, true, true);
    let debt = purge_is_admitted(9, 9, true, false, true);
    let early = purge_is_admitted(9, 9, true, true, false);
    assert(exact && !foreign && !open && !debt && !early); // checks erasure_purge_admission_rule with each_admission_prerequisite_is_required in store::account_erasure::retirement_deferral::purge_rules_tests::all_purge_conditions_are_required
}

fn an_unknown_purge_needs_exactly_the_absence_readback() {
    let deferred = unknown_purge_action(PurgeOutcome::Deferred, Some(false));
    let observed = unknown_purge_action(PurgeOutcome::Purged, Some(true));
    let unread = unknown_purge_action(PurgeOutcome::Purged, None);
    let absent = unknown_purge_action(PurgeOutcome::Purged, Some(false));
    assert(deferred is Unresolved && observed is Unresolved && unread is ReadSandbox && absent is Confirmed); // checks erasure_unknown_purge_rule with an_unknown_purge_needs_exactly_the_absence_readback in store::account_erasure::retirement_deferral::purge_rules_tests::only_a_purged_and_absent_row_confirms_an_unknown_commit
}
fn a_retired_claim_preserves_only_its_bound_deadline() {
    let bound = retired_claim_deadline(true, "owner", "owner", true, true, Some("end"));
    let active = retired_claim_deadline(false, "owner", "owner", true, true, Some("end"));
    let foreign = retired_claim_deadline(true, "other", "owner", true, true, Some("end"));
    let stale = retired_claim_deadline(true, "owner", "owner", false, true, Some("end"));
    let wrong_kind = retired_claim_deadline(true, "owner", "owner", true, false, Some("end"));
    let missing = retired_claim_deadline(true, "owner", "owner", true, true, None);
    let ghost exact = bound matches Some(deadline) && deadline@ == "end"@;
    assert(exact && active is None && foreign is None && stale is None && wrong_kind is None && missing is None); // checks erasure_retired_purge_claim_rule with a_retired_claim_preserves_only_its_bound_deadline in store::account_erasure::retirement_deferral::purge_rules_tests::retired_claims_require_the_original_owner_lease_kind_and_deadline
}

}
