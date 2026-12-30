use cma_core_store::segment_response_suffix::rules::{
    append_encoded_size, suffix_admission, suffix_range, within_budget, SuffixAdmission,
    SuffixRange,
};
use cma_core_store::segment_response_window::rules::response_window_end as suffix_boundary;

#[test]
fn suffix_requires_a_same_agent_tail_and_later_head() {
    use SuffixAdmission::{Conflict, Extend, Skip};
    assert_eq!(
        suffix_admission(false, Some(7), Some(("agt", 9, "tail")), 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission::<&str>(true, Some(7), None, 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission(true, None, Some(("agt", 9, "tail")), 10, "agt", 11),
        Skip
    );
    assert_eq!(
        suffix_admission(true, Some(7), Some(("agt", 9, "tail")), 10, "agt", 11),
        Extend {
            turn: 7,
            after: 8,
            tail: "tail"
        }
    );
    for (turn, owner, sequence, head) in [
        (0, "agt", 9, 11),
        (7, "other", 9, 11),
        (7, "agt", 6, 11),
        (7, "agt", 11, 12),
        (7, "agt", 9, 10),
        (7, "agt", 9, 9),
    ] {
        assert_eq!(
            suffix_admission(
                true,
                Some(turn),
                Some((owner, sequence, "tail")),
                10,
                "agt",
                head
            ),
            Conflict
        );
    }
}

#[test]
fn next_turn_lookup_stays_inside_the_certified_budget() {
    use SuffixRange::{Closed, Fallback, Lookup};
    assert_eq!(suffix_range(7, 8, true, 20, 2), Closed(8));
    assert_eq!(suffix_range(7, 7, true, 20, 2), Lookup(9));
    assert_eq!(suffix_range(7, 9, false, 9, 4), Lookup(9));
    assert_eq!(suffix_range(7, 10, false, 12, 2), Fallback);
    assert_eq!(
        suffix_range(u64::MAX - 1, u64::MAX, false, u64::MAX, 5),
        Lookup(u64::MAX)
    );
}

#[test]
fn absence_in_a_partial_lookup_cannot_end_the_response() {
    assert_eq!(suffix_boundary(None, 9, 10), None);
    assert_eq!(suffix_boundary(None, 9, 9), Some(9));
    assert_eq!(suffix_boundary(Some(8), 9, 10), Some(8));
}

#[test]
fn both_output_budgets_include_the_exact_limit() {
    assert!(within_budget(20, 1024, 20, 1024));
    assert!(!within_budget(21, 1024, 20, 1024));
    assert!(!within_budget(20, 1025, 20, 1024));
}

#[test]
fn encoded_row_size_saturates_without_wrapping() {
    assert_eq!(append_encoded_size(7, 9), 16);
    assert_eq!(append_encoded_size(usize::MAX - 1, 3), usize::MAX);
    assert_eq!(append_encoded_size(usize::MAX, usize::MAX), usize::MAX);
}
