use cma_core_store::sealed_retirement_discovery::rules::*;
use vstd::prelude::*;

verus! {
    pub fn invalid_page_wins_over_empty_buckets() {
        let expired = retirement_page_mode(200, 200, false, true);
        let empty = retirement_page_mode(200, 200, true, true);
        let accepted = retirement_page_mode(200, 200, true, false);
        let too_large = retirement_page_mode(201, 200, true, false);
        assert(expired is Invalid && empty is Empty && accepted is Scan && too_large is Invalid); // checks retirement_page_mode_rule as sealed-retirement-page-mode with sealed_retirement_discovery_client::invalid_page_wins_over_empty_buckets in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }

    pub fn cursor_keeps_exact_last_scanned_id() {
        let start = retirement_page_key(None);
        let after = retirement_page_key(Some("sbx_previous"));
        assert(start is StringId && (after matches RetirementPageKey::After(key) && key@ == "sbx_previous"@)); // checks retirement_page_key_rule as sealed-retirement-page-key with sealed_retirement_discovery_client::cursor_keeps_exact_last_scanned_id in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }

    pub fn continuation_belongs_to_the_last_scanned_row() {
        let early = retirement_page_checkpoint(49, 50);
        let last = retirement_page_checkpoint(50, 50);
        let extra = retirement_page_checkpoint(51, 50);
        assert(!early && last && !extra); // checks retirement_page_checkpoint_rule as sealed-retirement-page-checkpoint with sealed_retirement_discovery_client::continuation_belongs_to_the_last_scanned_row in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }

    pub fn only_a_sealed_or_exactly_admitted_retirement_is_due() {
        proof { reveal_strlit("retiring"); reveal_strlit("active"); reveal_strlit("retire_sandbox"); reveal_strlit("start_sandbox"); reveal_strlit("op"); reveal_strlit("other"); }
        let query = retirement_query();
        let ghost admitted = StoredRetirement {
            status: "retiring"@, lease_kind: "retire_sandbox"@, seal: StoredSeal::Missing,
            operator_id: Some("op"@), operator_fence: Some(7int), lease_id: Some("op"@), lease_fence: Some(7int),
        };
        let ghost sealed = StoredRetirement { seal: StoredSeal::WithReceipt, operator_id: None, operator_fence: None, ..admitted };
        let ghost open_seal = StoredRetirement { seal: StoredSeal::WithoutReceipt, ..admitted };
        let ghost active = StoredRetirement { status: "active"@, ..sealed };
        let ghost started = StoredRetirement { lease_kind: "start_sandbox"@, ..sealed };
        let ghost other_id = StoredRetirement { operator_id: Some("other"@), ..admitted };
        let ghost older_fence = StoredRetirement { operator_fence: Some(6int), ..admitted };
        let ghost no_admission = StoredRetirement { operator_id: None, operator_fence: None, lease_id: None, lease_fence: None, ..admitted };
        assert("retiring"@.len() != "active"@.len() && "op"@.len() != "other"@.len());
        assert("retire_sandbox"@[0] == 'r' && "start_sandbox"@[0] == 's');
        assert(retirement_selected(query, admitted) && retirement_selected(query, sealed) && query.unsealed_type@ == "missing"@ && !retirement_selected(query, open_seal) && !retirement_selected(query, active) && !retirement_selected(query, started) && !retirement_selected(query, other_id) && !retirement_selected(query, older_fence) && !retirement_selected(query, no_admission)); // checks retirement_query_rule as sealed-retirement-query with sealed_retirement_discovery_client::only_a_sealed_or_exactly_admitted_retirement_is_due in sealed_retirement_discovery::due_query_and_projection_keep_the_original_documents
    }

    pub fn a_seal_counts_by_its_receipt_and_an_admission_by_its_lease() {
        proof { reveal_strlit("op_id"); reveal_strlit("op_fence"); }
        let sealed = retirement_term_test(RetirementTerm::SealHasReceipt);
        let missing = retirement_term_test(RetirementTerm::SealMissing);
        let fence = retirement_term_test(RetirementTerm::OperatorFenceIsLeaseFence);
        assert("op_id"@.len() != "op_fence"@.len());
        assert((sealed matches RetirementTest::HasType(field, name) && field@ == "retirement_seal.receipt"@ && name@ == "object"@) && (missing matches RetirementTest::Absent(field) && field@ == "retirement_seal"@) && (fence matches RetirementTest::SameInLease(field) && field@ != "op_id"@)); // checks retirement_term_rule as sealed-retirement-term with sealed_retirement_discovery_client::a_seal_counts_by_its_receipt_and_an_admission_by_its_lease in sealed_retirement_discovery::due_query_and_projection_keep_the_original_documents
    }
}
