use cma_sandbox_adapter::resume_affinity_policy::*;
use vstd::prelude::*;

verus! {

pub fn placement_requires_the_exact_number_of_original_terms() {
    let unowned = resume_affinity_count(0, false);
    let operator = resume_affinity_count(1, false);
    let owned = resume_affinity_count(1, true);
    let duplicate = resume_affinity_count(2, true);
    assert(unowned && !operator && owned && !duplicate); // checks resume_affinity_count_rule with resume_affinity::placement_requires_the_exact_number_of_original_terms in resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
}

pub fn annotations_compare_the_exact_original_values() {
    proof { reveal_strlit("first"); reveal_strlit("second"); }
    let equal = resume_affinity_annotation(Some("first"), Some("first"));
    let other = resume_affinity_annotation(Some("first"), Some("second"));
    let absent = resume_affinity_annotation(None, None);
    let omitted = resume_affinity_annotation(None, Some("first"));
    assert(equal && !other && absent && !omitted); // checks resume_affinity_annotation_rule with resume_affinity::annotations_compare_the_exact_original_values in resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
}

pub fn cleared_receipt_requires_absent_current_placement() {
    let cleared = resume_affinity_cleared_node(None::<u8>, Some(17u8));
    let conflicting = resume_affinity_cleared_node(Some(9u8), Some(17u8));
    let absent = resume_affinity_cleared_node(Some(9u8), None::<u8>);
    assert(cleared == Ok(Some(17u8)) && conflicting == Err(()) && absent == Ok(None)); // checks resume_affinity_cleared_node_rule with resume_affinity::cleared_receipt_requires_absent_current_placement in resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
}

}
