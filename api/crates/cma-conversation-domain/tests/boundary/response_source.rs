use cma_conversation_domain::response_source::{
    output_memo_use, remembers_covered_read, response_ends, response_source_is_current,
    valid_response_row, valid_response_start, OutputMemoUse, MAX_RESPONSE_ROWS,
};

#[test]
fn a_source_matches_its_head_and_turn() {
    assert!(response_source_is_current(Some(4), Some(4), 8, 8));
    assert!(response_source_is_current(None, None, 8, 8));
    assert!(!response_source_is_current(Some(4), Some(4), 7, 8));
    assert!(!response_source_is_current(Some(4), Some(5), 8, 8));
    assert!(!response_source_is_current(Some(4), None, 8, 8));
}

#[test]
fn a_response_starts_with_its_turn() {
    assert!(valid_response_start(4, Some((4, true)), MAX_RESPONSE_ROWS));
    assert!(!valid_response_start(
        4,
        Some((4, true)),
        MAX_RESPONSE_ROWS + 1
    ));
    assert!(!valid_response_start(4, Some((5, true)), 2));
    assert!(!valid_response_start(4, Some((4, false)), 2));
    assert!(!valid_response_start(4, None, 0));
}

#[test]
fn response_rows_follow_each_other() {
    assert!(valid_response_row(4, 2, 6, 6, true));
    assert!(!valid_response_row(4, 2, 7, 8, true));
    assert!(!valid_response_row(4, 2, 6, 5, true));
    assert!(!valid_response_row(4, 2, 6, 6, false));
    assert!(!valid_response_row(u64::MAX, 1, 0, 6, true));
}

#[test]
fn a_response_ends_at_the_head_or_the_next_turn() {
    assert!(response_ends(4, 8, 8, false));
    assert!(response_ends(4, 4, 4, true));
    assert!(response_ends(4, 7, 8, true));
    assert!(!response_ends(4, 4, 8, true));
    assert!(!response_ends(4, 7, 8, false));
}

#[test]
fn a_kept_output_serves_only_its_own_reads() {
    for bound in [false, true] {
        for covered in [None, Some(false), Some(true)] {
            assert_eq!(output_memo_use(false, bound, covered), OutputMemoUse::Miss);
        }
        assert_eq!(
            output_memo_use(true, bound, Some(true)),
            OutputMemoUse::Serve
        );
    }
    assert_eq!(
        output_memo_use(true, true, Some(false)),
        OutputMemoUse::Miss
    );
    assert_eq!(output_memo_use(true, true, None), OutputMemoUse::Miss);
    assert_eq!(
        output_memo_use(true, false, Some(false)),
        OutputMemoUse::Compare
    );
    assert_eq!(output_memo_use(true, false, None), OutputMemoUse::Serve);
}

#[test]
fn a_complete_copy_remembers_sixty_four_reads() {
    assert!(remembers_covered_read(true, 63));
    assert!(!remembers_covered_read(true, 64));
    assert!(!remembers_covered_read(false, 0));
}
