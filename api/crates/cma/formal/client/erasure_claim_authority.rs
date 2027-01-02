use cma::store::account_erasure::sandbox_claims::authority::{
    claim_receipt_matches, claim_request, claim_write_action, sandbox_owner_debt_stage, sandbox_page_end, sandbox_quota_stage, ClaimReceipt, ClaimRequest, QuotaEvidence, SandboxPage, SandboxPageEnd,
};
use vstd::prelude::*;

verus! {
fn disabled_claims_preserve_existing_authority() {
    let first: &[bool] = &[true, false];
    let last: &[bool] = &[false, true];
    let clear: &[bool] = &[false, false];
    let wait_first = claim_request(None, first);
    let wait_last = claim_request(None, last);
    let clear_rows = claim_request(None, clear);
    let skip = claim_request(None, &[]);
    let missing = claim_request(Some(None), last);
    let read = claim_request(Some(Some("acd_expected")), first);
    assert forall |i: int| 0 <= i < clear@.len() implies !#[trigger] clear@[i] by {}
    assert(first@[0] && last@[1]);
    assert(wait_first is Wait && wait_last is Wait && clear_rows is Skip && skip is Skip && missing is Missing && (read matches ClaimRequest::Read(id) && id@ == "acd_expected"@)); // checks erasure_claim_request_rule with disabled_claims_preserve_existing_authority in store::account_erasure::sandbox_claims::authority_tests::claim_route_holds_a_retained_claim_when_disabled
}

fn every_receipt_attribute_is_required() {
    let retained = ClaimReceipt { deletion: "acd_expected", subject: Some("owner"), running: true, erasing_records: true };
    let exact = claim_receipt_matches("acd_expected", "owner", Some(retained));
    let other_receipt = claim_receipt_matches("acd_other", "owner", Some(retained));
    let other_owner = claim_receipt_matches("acd_expected", "other", Some(retained));
    let missing = claim_receipt_matches("acd_expected", "owner", None);
    let blocked = claim_receipt_matches("acd_expected", "owner", Some(ClaimReceipt { running: false, ..retained }));
    let wrong_step = claim_receipt_matches("acd_expected", "owner", Some(ClaimReceipt { erasing_records: false, ..retained }));
    assert(exact && !other_receipt && !other_owner && !missing && !blocked && !wrong_step); // checks erasure_claim_receipt_rule with every_receipt_attribute_is_required in store::account_erasure::sandbox_claims::authority_tests::only_the_exact_running_records_receipt_can_claim
}

fn a_claim_is_published_only_after_its_exact_readback() {
    let none = claim_write_action(0, None);
    let multiple = claim_write_action(2, Some(true));
    let unread = claim_write_action(1, None);
    let absent = claim_write_action(1, Some(false));
    let exact = claim_write_action(1, Some(true));
    assert(none is Wait && multiple is Wait && unread is ReadBack && absent is Wait && exact is Confirmed); // checks erasure_claim_write_rule with a_claim_is_published_only_after_its_exact_readback in store::account_erasure::sandbox_claims::authority_tests::exact_match_and_readback_are_both_required
}
fn even_an_origin_without_a_receipt_requires_quota_verification() {
    let legacy = QuotaEvidence { retirement_lease: false, slot_released: false, receipt_present: false, origin_present: false };
    let origin = QuotaEvidence { retirement_lease: false, slot_released: false, receipt_present: false, origin_present: true };
    let implicit = sandbox_quota_stage(&legacy, None);
    let read = sandbox_quota_stage(&origin, None);
    let verified = sandbox_quota_stage(&origin, Some(true));
    let refused = sandbox_quota_stage(&origin, Some(false));
    assert(implicit is CheckOwner && read is ReadQuotaReceipt && verified is CheckOwner && refused is Hold); // checks erasure_sandbox_quota_rule with even_an_origin_without_a_receipt_requires_quota_verification in store::account_erasure::sandbox_claims::authority_tests::each_quota_signal_requires_the_actual_release_receipt
}

fn owner_debt_closure_is_required_before_the_first_sandbox() {
    let first = sandbox_owner_debt_stage(true, None);
    let hold = sandbox_owner_debt_stage(true, Some(false));
    let ok = sandbox_owner_debt_stage(true, Some(true));
    let already = sandbox_owner_debt_stage(false, None);
    assert(first is Read && hold is Hold && ok is Qualify && already is Qualify); // checks erasure_sandbox_owner_debts_rule with owner_debt_closure_is_required_before_the_first_sandbox in store::account_erasure::sandbox_claims::authority_tests::the_first_sandbox_requires_owner_debts_to_be_closed
}

fn the_page_keeps_deferred_debt_and_its_original_failure() {
    let deferred = sandbox_page_end::<u64>(Ok(SandboxPage::Deferred));
    let deleted = sandbox_page_end::<u64>(Ok(SandboxPage::Removed(4)));
    let blocked = sandbox_page_end::<u64>(Ok(SandboxPage::Blocked));
    let failed = sandbox_page_end(Err(7u64));
    let ghost retained = deferred matches SandboxPageEnd::Commit(count) && count == 0;
    let ghost removed = deleted matches SandboxPageEnd::Commit(count) && count == 4;
    let ghost refused = blocked matches SandboxPageEnd::Abort(Ok(count)) && count == 0;
    let ghost original = failed matches SandboxPageEnd::Abort(Err(error)) && error == 7;
    assert(retained && removed && refused && original); // checks erasure_sandbox_page_end_rule with the_page_keeps_deferred_debt_and_its_original_failure in store::account_erasure::sandbox_claims::authority_tests::a_deferred_sandbox_keeps_its_debt_commit_but_releases_no_delete_count
}

}
