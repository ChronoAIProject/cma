use cma::store::account_erasure::retirement_deferral::debt_rules::supplemental_write;
use cma::store::account_erasure::retirement_deferral::debt_rules::{
    settle_supplement, supplement_outstanding, supplemental_identity_matches,
    supplemental_key_matches, supplements_complete, distinct_supplements, SupplementalDebt,
};
use vstd::prelude::*;

verus! {

fn exact_supplement_identity() {
    let mut debt = SupplementalDebt {
        field_count: 3,
        generation: 4,
        captured_generation: Some(4),
        shard: 17,
        fence: 9,
        resource_kind: Some("sandbox"),
        resource_id: Some("sbx_owner"),
        debt_kind: Some("credential_revoke"),
        null_source: true,
        exact_payload: true,
    };
    let exact = supplemental_identity_matches(&debt, "sbx_owner", 17);
    let other_sandbox = supplemental_identity_matches(&debt, "sbx_other", 17);
    let other_shard = supplemental_identity_matches(&debt, "sbx_owner", 18);
    debt.generation = 5;
    let changed_generation = supplemental_identity_matches(&debt, "sbx_owner", 17);
    debt.generation = 4;
    debt.exact_payload = false;
    let changed_payload = supplemental_identity_matches(&debt, "sbx_owner", 17);
    assert(exact && !other_sandbox && !other_shard && !changed_generation && !changed_payload); // checks erasure_supplement_identity_rule with exact_supplement_identity in store::account_erasure::retirement_deferral::debt_rules_tests::supplement_identity_matches_all_retained_fields
}

fn both_stored_keys_must_match() {
    let exact = supplemental_key_matches(Some("key"), Some("key"), "key");
    let wrong_id = supplemental_key_matches(Some("other"), Some("key"), "key");
    let wrong_debt_key = supplemental_key_matches(Some("key"), Some("other"), "key");
    let aliased = supplemental_key_matches(Some("other"), Some("other"), "key");
    let missing = supplemental_key_matches(None, Some("key"), "key");
    assert(exact && !wrong_id && !wrong_debt_key && !aliased && !missing); // checks erasure_supplement_key_rule with both_stored_keys_must_match in store::account_erasure::retirement_deferral::debt_rules_tests::supplement_key_needs_both_exact_values
}


fn supplemental_outstanding_starts_with_the_exact_distinct_keys() {
    let plan = supplement_outstanding(&["a", "b"]);
    let repeated_keys = ["a", "b", "a"];
    let repeated = supplement_outstanding(&repeated_keys);
    assert(!distinct_supplements(repeated_keys@, 3)) by {
        if distinct_supplements(repeated_keys@, 3) {
            assert(repeated_keys@[0]@ != repeated_keys@[2]@);
        }
    }
    assert(plan is Some && repeated is None); // checks erasure_supplement_outstanding_rule with supplemental_outstanding_starts_with_the_exact_distinct_keys in store::account_erasure::retirement_deferral::debt_rules_tests::outstanding_supplements_start_with_only_distinct_retained_keys
    let Some(plan) = plan else { return; };
    assert(plan.deep_view().contains("a"@));
    assert(plan.deep_view().contains("b"@));
    assert(!plan.deep_view().contains("c"@));
}

fn only_a_settled_and_outstanding_receipt_consumes_its_key() {
    let outstanding = supplement_outstanding(&["a", "b"]);
    assert(outstanding is Some);
    let Some(mut pending) = outstanding else { return; };
    let a = "a".to_string();
    let b = "b".to_string();
    let wrong = "c".to_string();
    let unsettled = settle_supplement(&mut pending, &a, false);
    let foreign = settle_supplement(&mut pending, &wrong, true);
    let settled = settle_supplement(&mut pending, &a, true);
    let repeated = settle_supplement(&mut pending, &a, true);
    assert(!unsettled && !foreign && settled && !repeated && pending.deep_view().contains("b"@)); // checks erasure_supplement_receipt_rule with only_a_settled_and_outstanding_receipt_consumes_its_key in store::account_erasure::retirement_deferral::debt_rules_tests::exact_settled_receipts_clear_their_supplement_only_once
    let remaining = settle_supplement(&mut pending, &b, true);
    assert(remaining);
}

fn retirement_waits_until_every_supplement_has_settled() {
    let outstanding = supplement_outstanding(&["a"]);
    assert(outstanding is Some);
    let Some(mut pending) = outstanding else { return; };
    let key = "a".to_string();
    let before = supplements_complete(&pending);
    let done = settle_supplement(&mut pending, &key, true);
    let after = supplements_complete(&pending);
    assert(!before && done && after); // checks erasure_supplements_complete_rule with retirement_waits_until_every_supplement_has_settled in store::account_erasure::retirement_deferral::debt_rules_tests::exact_settled_receipts_clear_their_supplement_only_once
}

fn a_prior_envelope_must_match_before_reuse() {
    let absent = supplemental_write(None);
    let all: &[bool] = &[true; 14];
    let first: &[bool] = &[false, true, true, true, true, true, true, true, true, true, true, true, true, true];
    let last: &[bool] = &[true, true, true, true, true, true, true, true, true, true, true, true, true, false];
    let exact = supplemental_write(Some(all));
    let wrong_first = supplemental_write(Some(first));
    let wrong_last = supplemental_write(Some(last));
    let missing = supplemental_write(Some(&[true; 13]));
    assert forall |i: int| 0 <= i < 14 implies #[trigger] all@[i] by {}
    assert(!first@[0] && !last@[13]);
    assert(absent is Insert && exact is Reuse && wrong_first is Refuse && wrong_last is Refuse && missing is Refuse); // checks erasure_supplemental_write_rule with a_prior_envelope_must_match_before_reuse in store::account_erasure::retirement_deferral::debt_rules_tests::a_supplement_uses_only_the_previous_envelope_or_an_observed_absence
}

}
