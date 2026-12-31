use cma_conversation_domain::output_pages::{
    output_points_match, valid_output_change_coverage, valid_output_change_row,
    valid_output_page_bound, valid_output_point_references, valid_output_source_coverage,
    valid_output_source_row, OutputPageKind,
};

#[test]
fn indexed_page_bounds_keep_the_two_budgets() {
    use OutputPageKind::{Changes, Source};

    for (kind, limit, expected) in [
        (Changes, 0, false),
        (Changes, 1, true),
        (Changes, 8, true),
        (Changes, 9, false),
        (Source, 0, false),
        (Source, 1, true),
        (Source, 32, true),
        (Source, 33, false),
    ] {
        assert_eq!(valid_output_page_bound(kind, limit), expected);
    }
}

#[test]
fn ordinal_pages_cover_the_exact_remaining_interval() {
    for (head, from, limit, count, expected) in [
        (20, 2, 8, 8, true),
        (20, 2, 8, 7, false),
        (20, 18, 8, 2, true),
        (20, 18, 8, 1, false),
        (20, 18, 8, 3, false),
        (20, 20, 8, 0, true),
        (20, 21, 8, 0, false),
        (u64::MAX, u64::MAX - 1, 8, 1, true),
    ] {
        assert_eq!(
            valid_output_change_coverage(head, from, limit, count),
            expected
        );
    }
}

#[test]
fn source_pages_keep_the_original_turn_and_head() {
    for (turn, head, after, limit, count, expected) in [
        (5, 12, 4, 8, 8, true),
        (5, 12, 3, 8, 8, false),
        (5, 12, 4, 8, 7, false),
        (5, 12, 11, 8, 1, true),
        (5, 12, 12, 8, 0, true),
        (5, 12, 13, 8, 0, false),
        (0, 0, 0, 1, 0, true),
        (u64::MAX, u64::MAX, u64::MAX - 1, 1, 1, true),
    ] {
        assert_eq!(
            valid_output_source_coverage(turn, head, after, limit, count),
            expected
        );
    }
}

#[test]
fn point_requests_refuse_empty_duplicate_and_unordered_references() {
    assert!(!valid_output_point_references(&[]));
    assert!(valid_output_point_references(&[0]));
    assert!(valid_output_point_references(&[1, 5, 7]));
    assert!(!valid_output_point_references(&[1, 5, 5]));
    assert!(!valid_output_point_references(&[1, 5, 2]));
    assert!(valid_output_point_references(&(0..32).collect::<Vec<_>>()));
    assert!(!valid_output_point_references(&(0..33).collect::<Vec<_>>()));
}

#[test]
fn point_reads_return_exactly_the_requested_rows() {
    assert!(output_points_match(&[5, 7], &[5, 7], true, 7));
    assert!(!output_points_match(&[5, 7], &[5, 7], false, 7));
    assert!(!output_points_match(&[5, 7], &[5, 7], true, 6));
    assert!(!output_points_match(&[5, 7], &[5, 6], true, 7));
    assert!(!output_points_match(&[5, 7], &[7, 5], true, 7));
    assert!(!output_points_match(&[5, 7], &[5], true, 7));
    assert!(!output_points_match(&[5], &[5, 7], true, 7));
}

#[test]
fn page_rows_follow_their_position_without_a_gap() {
    assert!(valid_output_source_row(4, 0, 5, true));
    assert!(valid_output_source_row(4, 1, 6, true));
    assert!(!valid_output_source_row(4, 1, 7, true));
    assert!(!valid_output_source_row(4, 0, 4, true));
    assert!(!valid_output_source_row(4, 0, 5, false));
    assert!(!valid_output_source_row(u64::MAX, 0, 0, true));

    assert!(valid_output_change_row(4, 0, 4, true));
    assert!(valid_output_change_row(4, 1, 5, true));
    assert!(!valid_output_change_row(4, 1, 6, true));
    assert!(!valid_output_change_row(4, 0, 3, true));
    assert!(!valid_output_change_row(4, 0, 4, false));
    assert!(!valid_output_change_row(u64::MAX, 1, 0, true));
}
