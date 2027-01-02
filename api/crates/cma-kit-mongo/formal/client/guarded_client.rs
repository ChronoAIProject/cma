use cma_kit_mongo::guarded::rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn a_retired_status_is_one_of_three(open: &str)
    requires open@ != "retired"@ && open@ != "deleted"@ && open@ != "removed"@,
{
    let retired = retired_status("retired");
    let deleted = retired_status("deleted");
    let removed = retired_status("removed");
    let other = retired_status(open);
    assert(retired && deleted && removed && !other); // checks retired_status_rule as log-retirement-status with guarded_client::a_retired_status_is_one_of_three in guarded::tests::preemption_skips_only_absent_or_terminal_rows
}

pub fn a_retirement_takes_the_next_fence() {
    let first = retirement_fence(StoredLease::Absent);
    let zero = retirement_fence(StoredLease::Fence(0));
    let next = retirement_fence(StoredLease::Fence(7));
    let last = retirement_fence(StoredLease::Fence(i64::MAX));
    let negative = retirement_fence(StoredLease::Fence(-1));
    let unfenced = retirement_fence(StoredLease::Unfenced);
    let other = retirement_fence(StoredLease::Other);
    assert(first == Ok::<_, FenceRefusal>(RetirementFence { current: None, next: 1 }) && zero == Ok::<_, FenceRefusal>(RetirementFence { current: Some(0), next: 1 }) && next == Ok::<_, FenceRefusal>(RetirementFence { current: Some(7), next: 8 }) && last == Err::<RetirementFence, _>(FenceRefusal::Exhausted) && negative == Err::<RetirementFence, _>(FenceRefusal::InvalidFence) && unfenced == Err::<RetirementFence, _>(FenceRefusal::InvalidFence) && other == Err::<RetirementFence, _>(FenceRefusal::InvalidLease)); // checks retirement_fence_rule as log-retirement-fence with guarded_client::a_retirement_takes_the_next_fence in guarded::tests::preempt_replacement_keeps_existing_update_fields
}

pub fn a_retirement_writes_only_the_row_it_read() {
    let held = retirement_condition(Some(7));
    let free = retirement_condition(None);
    assert(held.fence.0@ == "op_lease.op_fence"@ && held.fence.1 == Some(7i64) && free.fence.1 is None && held.closed.0@ == "status"@ && held.closed.1[0]@ == "retired"@ && held.closed.1[1]@ == "deleted"@ && held.closed.1[2]@ == "removed"@); // checks retirement_condition_rule as log-retirement-condition with guarded_client::a_retirement_writes_only_the_row_it_read in guarded::tests::preempt_replacement_keeps_existing_update_fields
}

    pub fn check_update_matched(matched: u64) {
        let confirmed = update_matched(matched);
        let empty = update_matched(0);
        let multiple = update_matched(2);
        assert(confirmed == (matched >= 1) && !empty && multiple); // checks update_matched_rule with guarded_client::check_update_matched in guarded::tests::guard_readback_and_match_count_keep_the_exact_outcome
    }

pub fn check_readable_fence() {
    let none = readable_fence(StoredLease::Absent);
    let last = readable_fence(StoredLease::Fence(i64::MAX));
    let negative = readable_fence(StoredLease::Fence(-1));
    let malformed = readable_fence(StoredLease::Unfenced);
    let bad_lease = readable_fence(StoredLease::Other);
    assert(none == Ok(None) && last == Ok(Some(i64::MAX)) && negative == Err(FenceRefusal::InvalidFence) && malformed == Err(FenceRefusal::InvalidFence) && bad_lease == Err(FenceRefusal::InvalidLease)); // checks readable_fence_rule with guarded_client::check_readable_fence in guarded::tests::stored_fence_keeps_the_exact_decode_diagnostics
}

pub fn check_unmatched_write() {
    let stale = unmatched_write(FenceCheck::StaleFence);
    let echoed = unmatched_write(FenceCheck::Current);
    let absent = unmatched_write(FenceCheck::Superseded);
    assert(stale is StaleFence && echoed is Superseded && absent is Superseded); // checks unmatched_write_rule with guarded_client::check_unmatched_write in guarded::tests::guard_readback_and_match_count_keep_the_exact_outcome
}

pub fn check_preemption_row() {
    proof { reveal_strlit("ready"); reveal_strlit("removed"); reveal_strlit("retired"); reveal_strlit("deleted"); }
    let gone = preemption_row::<u8>(None);
    let retired = preemption_row(Some((7u8, Some("retired"))));
    let deleted = preemption_row(Some((7u8, Some("deleted"))));
    let removed = preemption_row(Some((7u8, Some("removed"))));
    let open = preemption_row(Some((7u8, Some("ready"))));
    let no_status = preemption_row(Some((9u8, None)));
    assert(gone is None && retired is None && deleted is None && removed is None && open == Some(7u8) && no_status == Some(9u8)); // checks preemption_row_rule with guarded_client::check_preemption_row in guarded::tests::preemption_skips_only_absent_or_terminal_rows
}

pub fn check_descendant_path(path: &[u8], parent: &[u8]) {
    let inside = descendant_path(path, parent);
    assert(inside <==> parent@.len() < path@.len() && path@[parent@.len() as int] == b'.' && parent@ == path@.take(parent@.len() as int)); // checks descendant_path_rule with guarded_client::check_descendant_path in guarded::tests::mutations_cannot_rewrite_protected_paths
}

pub fn check_protected_path(path: &str, protected: &str) {
    let overlap = protected_path(path, protected);
    assert(overlap <==> path@ == protected@ || path_descendant(path.spec_bytes(), protected.spec_bytes()) || path_descendant(protected.spec_bytes(), path.spec_bytes())); // checks protected_path_rule with guarded_client::check_protected_path in guarded::tests::mutations_cannot_rewrite_protected_paths
}

pub fn check_update_fields(prefixed: &str, unprefixed: &str, empty: &str)
    requires
        prefixed.spec_bytes().len() > 0, prefixed.spec_bytes()[0] == b'$',
        unprefixed.spec_bytes().len() > 0, unprefixed.spec_bytes()[0] != b'$',
        empty.spec_bytes().len() == 0,
{
    let scalar = update_fields::<u8>(unprefixed, None);
    let replacement = update_fields(unprefixed, Some(7u8));
    let missing_operator = update_fields(empty, Some(9u8));
    let document = update_fields(prefixed, Some(17u8));
    assert(scalar == Err(MutationRefusal::DocumentRequired) && replacement == Err(MutationRefusal::OperatorRequired) && missing_operator == Err(MutationRefusal::OperatorRequired) && document == Ok(17u8)); // checks update_fields_rule with guarded_client::check_update_fields in guarded::tests::mutation_reports_the_first_refusal_in_document_order
}

pub fn check_mutation_path(operator: &str, source: &str, target: Option<&str>, protected: &str) {
    let allowed = mutation_path(operator, source, target, protected);
    let ghost denied = protected_path_rule(source, protected, true) || (operator@ == "$rename"@ && (target matches Some(name) && protected_path_rule(name, protected, true)));
    assert((denied ==> allowed == Err(MutationRefusal::ProtectedField)) && (!denied ==> allowed == Ok(()))); // checks mutation_path_rule with guarded_client::check_mutation_path in guarded::tests::mutation_reports_the_first_refusal_in_document_order
}

pub fn check_fence_diagnostic() {
    let negative = fence_diagnostic(StoredLease::Fence(-1), FenceRefusal::InvalidFence);
    let malformed = fence_diagnostic(StoredLease::Unfenced, FenceRefusal::InvalidFence);
    let lease = fence_diagnostic(StoredLease::Other, FenceRefusal::InvalidLease);
    let overflow = fence_diagnostic(StoredLease::Fence(i64::MAX), FenceRefusal::Exhausted);
    assert(negative@ == "op_fence must not be negative"@ && malformed@ == "invalid stored op_fence"@ && lease@ == "invalid stored op_lease"@ && overflow@ == "op_fence exceeds the BSON integer range"@); // checks fence_diagnostic_rule with guarded_client::check_fence_diagnostic in guarded::tests::stored_fence_keeps_the_exact_decode_diagnostics
}

pub fn check_mutation_diagnostic() {
    let scalar = mutation_diagnostic(MutationRefusal::DocumentRequired);
    let replace = mutation_diagnostic(MutationRefusal::OperatorRequired);
    let protected = mutation_diagnostic(MutationRefusal::ProtectedField);
    assert(scalar@ == "expected an update document"@ && replace@ == "expected an update operator"@ && protected@ == "guarded mutation touches a protected lifecycle field"@); // checks mutation_diagnostic_rule with guarded_client::check_mutation_diagnostic in guarded::tests::mutation_reports_the_first_refusal_in_document_order
}

pub fn check_additional_lifecycle_predicate() {
    let empty = additional_lifecycle_predicate(19u64, true);
    let selected = additional_lifecycle_predicate(23u64, false);
    assert(empty is None && selected == Some(23u64)); // checks additional_lifecycle_predicate_rule with guarded_client::check_additional_lifecycle_predicate in guarded::tests::lifecycle_filter_keeps_the_caller_conjunct_and_distinguishes_lease_shapes
}

}
