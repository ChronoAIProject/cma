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

pub fn affinity_matches_advance_to_distinct_live_terms() {
    let first = resume_affinity_next_match(0, Some(1), 4);
    let reused = resume_affinity_next_match(2, Some(1), 4);
    let interleaved = resume_affinity_next_match(2, Some(3), 4);
    let beyond = resume_affinity_next_match(2, Some(4), 4);
    let missing = resume_affinity_next_match(2, None, 4);
    assert(first == Some(2) && reused.is_none() && interleaved == Some(4) && beyond.is_none() && missing.is_none()); // checks resume_affinity_next_match_rule with resume_affinity::affinity_matches_advance_to_distinct_live_terms in resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
}

pub fn affinity_match_requires_each_admitted_term() {
    let none = resume_affinity_complete(0, 0);
    let complete = resume_affinity_complete(2, 2);
    let partial = resume_affinity_complete(1, 2);
    let extra = resume_affinity_complete(3, 2);
    assert(none && complete && !partial && !extra); // checks resume_affinity_complete_rule with resume_affinity::affinity_match_requires_each_admitted_term in resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
}

pub fn affinity_patch_plan_retains_each_original_term() {
    let unchanged = resume_affinity_patch_plan(None::<u8>, None);
    let clear = resume_affinity_patch_plan(Some(7u8), None);
    let insert = resume_affinity_patch_plan(None, Some(8u8));
    let replace = resume_affinity_patch_plan(Some(7u8), Some(8u8));
    proof {
        let cleared = clear.is_some() && clear.unwrap().previous == Some(7) && clear.unwrap().next.is_none() && clear.unwrap().clear;
        let inserted = insert.is_some() && insert.unwrap().previous.is_none() && insert.unwrap().next == Some(8) && !insert.unwrap().clear;
        let changed = replace.is_some() && replace.unwrap().previous == Some(7) && replace.unwrap().next == Some(8) && !replace.unwrap().clear;
        assert(unchanged.is_none() && cleared && inserted && changed); // checks resume_affinity_patch_plan_rule with resume_affinity::affinity_patch_plan_retains_each_original_term in resume_affinity::native_resume_patch_plan_uses_original_terms
    }
}

}
