use cma_usage::allocated_inventory_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn rejects_empty_and_oversized_pages() {
    let empty = inventory_page_limit(0);
    let first = inventory_page_limit(1);
    let last = inventory_page_limit(32);
    let oversized = inventory_page_limit(33);
    assert(empty.is_none() && first == Some(1) && last == Some(32) && oversized.is_none()); // checks inventory_page_limit_rule as inventory_page_limit with allocated_inventory_rules::rejects_empty_and_oversized_pages in allocated_inventory::retains_original_inventory_boundaries
}

pub fn a_complete_inventory_needs_no_resume_cursor() {
    let complete = InventoryFields {
        version: Some(1), issuer: Some("issuer"), registered: Some(7), unresolved: Some(7),
        complete: Some(true), after: None,
    };
    let missing_after = InventoryFields { complete: Some(false), ..complete };
    let incomplete = InventoryFields { after: Some("last"), ..missing_after };
    let wrong_count = InventoryFields { unresolved: Some(8), ..incomplete };
    let finished = inventory_admission(&complete, "issuer");
    let missing = inventory_admission(&missing_after, "issuer");
    let resume = inventory_admission(&incomplete, "issuer");
    let rejected = inventory_admission(&wrong_count, "issuer");
    assert(finished is Finished && missing is Corrupt && (resume matches InventoryAdmission::Resume(position) && position.after@ == "last"@ && position.registered == 7) && rejected is Corrupt); // checks inventory_admission_rule as inventory_admission with allocated_inventory_rules::a_complete_inventory_needs_no_resume_cursor in allocated_inventory::retains_original_inventory_boundaries
}

pub fn only_the_retained_candidate_advances() {
    let first = inventory_advance(7, "next", true);
    let not_retained = inventory_advance(7, "next", false);
    let overflow = inventory_advance(i64::MAX, "next", true);
    assert((first matches Some(position) && position.after@ == "next"@ && position.registered == 8) && not_retained.is_none() && overflow.is_none()); // checks inventory_advance_rule as inventory_advance with allocated_inventory_rules::only_the_retained_candidate_advances in allocated_inventory::retains_original_inventory_boundaries
}

pub fn same_progress_fields_are_written_for_both_write_kinds() {
    let position = InventoryPosition { after: "last", registered: 7 };
    let first = inventory_write(false, &position, None);
    let final_page = inventory_write(true, &position, Some("at"));
    assert(first.kind is Insert && first.after@ == "last"@ && first.registered == 7 && first.unresolved == 7 && first.completed_at.is_none() && final_page.kind is Replace && final_page.registered == 7 && final_page.unresolved == 7 && (final_page.completed_at matches Some(at) && at@ == "at"@)); // checks inventory_write_rule as inventory_write with allocated_inventory_rules::same_progress_fields_are_written_for_both_write_kinds in allocated_inventory::retains_original_inventory_boundaries
}

pub fn inventory_completion_uses_the_actual_empty_read() {
    let found = inventory_candidate(Some(19u64), "checked");
    let exhausted = inventory_candidate::<u64>(None, "checked");
    assert((found matches InventoryCandidate::Checkpoint(19u64)) && (exhausted matches InventoryCandidate::Complete(at) && at@ == "checked"@)); // checks inventory_candidate_rule as inventory_candidate with allocated_inventory_rules::inventory_completion_uses_the_actual_empty_read in allocated_inventory::retains_original_inventory_boundaries
}

}
