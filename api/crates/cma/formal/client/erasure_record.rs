use cma::store::account_erasure::record_rules::{
    debt_page, erasure_batch_completion, erasure_claim_plan, erasure_cohort, namespace_progress, page_admission, page_progress, page_read, record_prerequisite, record_route, record_selector, restart_record_scan, valid_claim_operations, BatchFailure, ClaimOperation, DebtPage, NamespaceReceipt, RecordBatchCompletion, RecordRestart, SelectorClass, SelectorObservation, SelectorQuery, first_selector_match,
};
use vstd::prelude::*;

verus! {

fn each_nonempty_cohort_is_complete_and_bounded() {
    let no_targets = erasure_cohort(0, 0, false);
    let maximum = erasure_cohort(64, 64, false);
    let beyond_maximum = erasure_cohort(65, 65, false);
    let repeated_subject = erasure_cohort(5, 4, false);
    let empty_subject = erasure_cohort(5, 5, true);
    assert(no_targets is Empty && maximum is CheckQualification && beyond_maximum is Invalid && repeated_subject is Invalid && empty_subject is Invalid); // checks erasure_cohort_rule with each_nonempty_cohort_is_complete_and_bounded in store::account_erasure::record_rules_tests::a_real_account_cohort_has_distinct_nonempty_subjects_within_the_bound
}

fn a_claim_requires_qualification_before_operation_validation() {
    let disabled = erasure_claim_plan(false, false, Some(false));
    let unqualified = erasure_claim_plan(true, false, Some(true));
    let read = erasure_claim_plan(true, true, None);
    let invalid = erasure_claim_plan(true, true, Some(false));
    let valid = erasure_claim_plan(true, true, Some(true));
    assert(disabled is Prepare && unqualified is Unqualified && read is ReadOperations && invalid is InvalidOperations && valid is Prepare); // checks erasure_claim_plan_rule with a_claim_requires_qualification_before_operation_validation in store::account_erasure::record_rules_tests::claim_operations_are_read_only_after_sandbox_claims_are_qualified
}

fn a_claim_map_cannot_omit_an_owner_or_include_an_invalid_operation() {
    let owners: &[&str] = &["a", "b"];
    let valid: &[ClaimOperation] = &[
        ClaimOperation { owner: "a", valid_id: true },
        ClaimOperation { owner: "b", valid_id: true },
    ];
    let bad_first: &[ClaimOperation] = &[
        ClaimOperation { owner: "a", valid_id: false },
        ClaimOperation { owner: "b", valid_id: true },
    ];
    let bad_last: &[ClaimOperation] = &[
        ClaimOperation { owner: "a", valid_id: true },
        ClaimOperation { owner: "b", valid_id: false },
    ];
    let wrong_owner: &[ClaimOperation] = &[
        ClaimOperation { owner: "a", valid_id: true },
        ClaimOperation { owner: "c", valid_id: true },
    ];
    let exact = valid_claim_operations(owners, valid);
    let first = valid_claim_operations(owners, bad_first);
    let last = valid_claim_operations(owners, bad_last);
    let other = valid_claim_operations(owners, wrong_owner);
    let empty = valid_claim_operations(&[], &[]);
    assert forall |i: int| 0 <= i < 2 implies #[trigger] valid@[i].owner@ == owners@[i]@
        && valid@[i].valid_id by {}
    assert(!bad_first@[0].valid_id && !bad_last@[1].valid_id && wrong_owner@[1].owner@ != owners@[1]@);
    assert(exact && !first && !last && !other && empty); // checks erasure_claim_operations_rule with a_claim_map_cannot_omit_an_owner_or_include_an_invalid_operation in store::account_erasure::record_rules_tests::the_claim_map_requires_exact_owners_and_valid_operations
}

fn partial_progress_retains_the_cause_and_either_wait() {
    let ok = erasure_batch_completion::<u64>(None, true, true);
    let direct = erasure_batch_completion(Some(BatchFailure { cause: 7u64, blocks: true }), false, true);
    let current_wait = erasure_batch_completion(Some(BatchFailure { cause: 7u64, blocks: true }), true, false);
    let prior_wait = erasure_batch_completion(Some(BatchFailure { cause: 7u64, blocks: false }), true, true);
    let retry = erasure_batch_completion(Some(BatchFailure { cause: 7u64, blocks: false }), true, false);
    let ghost direct_exact = direct matches RecordBatchCompletion::Failed(cause) && cause == 7;
    let ghost current_exact = current_wait matches RecordBatchCompletion::Interrupted { cause, waiting: true } && cause == 7;
    let ghost prior_exact = prior_wait matches RecordBatchCompletion::Interrupted { cause, waiting: true } && cause == 7;
    let ghost retry_exact = retry matches RecordBatchCompletion::Interrupted { cause, waiting: false } && cause == 7;
    assert(ok is Complete && direct_exact && current_exact && prior_exact && retry_exact); // checks erasure_batch_completion_rule with partial_progress_retains_the_cause_and_either_wait in store::account_erasure::record_rules_tests::interrupted_pages_keep_the_original_error_wait_and_progress
}

fn a_destructive_or_outbox_page_uses_the_actual_confirmed_verdict() {
    let skip = page_admission("sandboxes", false, None);
    let before_outbox = page_admission("outbox_debts", false, None);
    let before_reference = page_admission("sandboxes", true, None);
    let outbox_refused = page_admission("outbox_debts", false, Some(false));
    let reference_refused = page_admission("sandboxes", true, Some(false));
    let allowed = page_admission("sandboxes", true, Some(true));
    assert(skip is Apply && before_outbox is ReadConfirmation && before_reference is ReadConfirmation && outbox_refused is Wait && reference_refused is Wait && allowed is Apply); // checks erasure_page_admission_rule with a_destructive_or_outbox_page_uses_the_actual_confirmed_verdict in store::account_erasure::record_rules_tests::destructive_and_outbox_pages_wait_for_their_actual_claim
}

fn an_execution_delete_needs_its_own_qualification() {
    let delete = record_route(true, false, false, Some(true));
    let refused = record_route(true, true, false, Some(true));
    let execution = record_route(true, true, true, None);
    let probe = record_route(false, true, true, None);
    let redact = record_route(false, false, false, Some(true));
    let keep = record_route(false, true, false, Some(false));
    assert(delete is CheckDelete && refused is BlockExecution && execution is EraseExecution && probe is ReadReferences && redact is Redact && keep is Keep); // checks erasure_record_route_rule with an_execution_delete_needs_its_own_qualification in store::account_erasure::record_rules_tests::a_destructive_match_precedes_reference_redaction
}

fn a_record_page_needs_billing_and_the_retained_profile_snapshot() {
    let hold = record_prerequisite(true, false, false);
    let billing = record_prerequisite(false, false, true);
    let profiles = record_prerequisite(false, true, false);
    let page = record_prerequisite(false, true, true);
    assert(hold is Wait && billing is ReadBilling && profiles is ReadProfiles && page is ReadPage); // checks erasure_record_prerequisite_rule with a_record_page_needs_billing_and_the_retained_profile_snapshot in store::account_erasure::record_rules_tests::the_batch_checks_billing_before_reading_profiles_or_a_delete_page
}

fn page_progress_requires_a_clear_page_and_preserves_the_read_limit() {
    let continuation = page_progress(false, false, true, false, 63);
    let limit = page_progress(false, false, true, false, 64);
    let incomplete = page_progress(false, false, false, true, 63);
    let conflict = page_progress(false, true, true, false, 0);
    let waiting = page_progress(true, false, true, false, 0);
    assert(continuation.save_position && continuation.advance && continuation.read_next && limit.save_position && limit.advance && !limit.read_next && incomplete.save_position && !incomplete.advance && !incomplete.read_next && !conflict.save_position && !waiting.save_position && !waiting.advance); // checks erasure_page_progress_rule with page_progress_requires_a_clear_page_and_preserves_the_read_limit in store::account_erasure::record_rules_tests::only_an_uncontested_page_advances_and_the_scan_stops_at_the_real_bound
}

fn a_resumed_scan_reopens_when_any_namespace_evidence_changes() {
    let unchanged = namespace_progress(
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        true, true,
    );
    let appeared = namespace_progress(
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(false), usage_absent: Some(false) },
        true, true,
    );
    let absent_evidence = namespace_progress(
        NamespaceReceipt { allocation_absent: None, observer_absent: Some(true), usage_absent: Some(false) },
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        true, true,
    );
    let execution = namespace_progress(
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        NamespaceReceipt { allocation_absent: Some(false), observer_absent: Some(true), usage_absent: Some(false) },
        false, true,
    );
    assert(!unchanged.restart && !unchanged.prepare_indexes && appeared.restart && appeared.prepare_indexes && absent_evidence.restart && absent_evidence.prepare_indexes && execution.restart && execution.prepare_indexes); // checks erasure_namespace_progress_rule with a_resumed_scan_reopens_when_any_namespace_evidence_changes in store::account_erasure::record_rules_tests::an_unknown_or_changed_namespace_reopens_indexes_and_the_scan
}

fn only_real_outbox_removals_release_the_exact_count() {
    let hold = debt_page(None);
    let clear = debt_page(Some(0));
    let counted = debt_page(Some(12));
    let ghost exact = counted matches DebtPage::Count(count) && count == 12;
    assert(hold is Wait && clear is Continue && exact); // checks erasure_debt_page_rule with only_real_outbox_removals_release_the_exact_count in store::account_erasure::record_rules_tests::outbox_wait_zero_and_acknowledged_count_are_distinct
}

fn only_a_complete_empty_page_leaves_the_current_collection() {
    let save = page_read(true, false);
    let advance = page_read(true, true);
    let inspect_final = page_read(false, true);
    let inspect_incomplete = page_read(false, false);
    assert(save is Save && advance is Advance && inspect_final is Inspect && inspect_incomplete is Inspect); // checks erasure_page_read_rule with only_a_complete_empty_page_leaves_the_current_collection in store::account_erasure::record_rules_tests::an_empty_nonfinal_page_saves_the_scan_position
}

fn only_a_namespace_change_reuses_existing_billing_progress() {
    let names = restart_record_scan::<u64, u64>(RecordRestart::NamespaceChanged, Some(12), true);
    let inventory = restart_record_scan::<u64, u64>(RecordRestart::InventoryExpanded, Some(12), true);
    let late = restart_record_scan::<u64, u64>(RecordRestart::LateReference, Some(12), true);
    assert(names.operation == 0 && names.after is None && names.selector is None && names.billing_after == Some(12) && names.billing_checked && !names.rebuild_references && inventory.billing_after is None && !inventory.billing_checked && !inventory.rebuild_references && late.billing_after is None && !late.billing_checked && late.rebuild_references); // checks erasure_record_restart_rule with only_a_namespace_change_reuses_existing_billing_progress in store::account_erasure::record_rules_tests::each_scan_restart_preserves_only_the_right_checkpoints
}

fn only_deletion_may_use_a_selector_from_another_scan_pass() {
    let class = SelectorClass { indexed: true, destructive: true, reference: true, proven_absent: true };
    let other = record_selector(&class, false);
    let current = record_selector(&class, true);
    let plain = SelectorClass { indexed: true, destructive: false, reference: false, proven_absent: false };
    let neutral = record_selector(&plain, true);
    assert(other.test_delete && !other.confirm_page && !other.test_reference && !other.test_absence && !other.attribute_hold && current.test_delete && current.confirm_page && current.test_reference && current.test_absence && current.attribute_hold && neutral.attribute_hold && !neutral.confirm_page && !neutral.test_delete); // checks erasure_record_selector_rule with only_deletion_may_use_a_selector_from_another_scan_pass in store::account_erasure::record_rules_tests::off_pass_rules_may_delete_but_cannot_confirm_redact_or_attribute
}


fn the_ordered_match_returns_the_first_eligible_context() {
    let off = record_selector(&SelectorClass { indexed: true, destructive: true, reference: true, proven_absent: true }, false);
    let current = record_selector(&SelectorClass { indexed: true, destructive: true, reference: true, proven_absent: true }, true);
    let rows: &[SelectorObservation] = &[
        SelectorObservation { selection: Some(off), context: 3, matched: true },
        SelectorObservation { selection: Some(current), context: 4, matched: true },
        SelectorObservation { selection: Some(current), context: 5, matched: true },
    ];
    let deletion = first_selector_match(SelectorQuery::Delete, rows);
    let references = first_selector_match(SelectorQuery::Reference, rows);
    let absence = first_selector_match(SelectorQuery::Absence, rows);
    let hold = first_selector_match(SelectorQuery::HoldOwner, rows);
    let remaining = first_selector_match(SelectorQuery::RemainingOwner, rows);
    let empty = first_selector_match(SelectorQuery::Delete, &[]);
    let off_only = &[SelectorObservation { selection: Some(off), context: 3, matched: true }];
    let off_confirmation = first_selector_match(SelectorQuery::Confirm, off_only);
    let current_confirmation = first_selector_match(SelectorQuery::Confirm, rows);
    assert(deletion == Some(3) && references == Some(4) && absence == Some(4) && hold == Some(4) && remaining == Some(3) && empty is None && off_confirmation is None && current_confirmation == Some(4)); // checks erasure_ordered_selector_rule with the_ordered_match_returns_the_first_eligible_context in store::account_erasure::records::record_selector_tests::suggestions_include_the_indexed_author_and_unindexed_agent_without_losing_protection
}
}
