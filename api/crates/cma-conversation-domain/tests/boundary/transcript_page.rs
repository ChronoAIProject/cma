use cma_conversation_domain::transcript_page::{
    transcript_page_end, transcript_page_includes_message, transcript_page_matches_head,
    transcript_page_successor, valid_transcript_page,
};

#[test]
fn transcript_pages_require_complete_increasing_bounds() {
    for (turn, after, through, limit, expected) in [
        (None, None, None, 1, true),
        (None, None, None, 32, true),
        (None, None, None, 0, false),
        (Some(1), Some(0), Some(1), 32, true),
        (Some(1), Some(u64::MAX - 1), Some(u64::MAX), 1, true),
        (Some(1), Some(0), Some(1), 33, false),
        (None, Some(0), Some(1), 1, false),
        (Some(1), None, Some(1), 1, false),
        (Some(1), Some(0), None, 1, false),
        (Some(0), Some(0), Some(1), 1, false),
        (Some(1), Some(1), Some(1), 1, false),
        (Some(1), Some(2), Some(1), 1, false),
    ] {
        assert_eq!(valid_transcript_page(turn, after, through, limit), expected);
    }
}

#[test]
fn a_page_stays_inside_its_snapshot_and_turn() {
    assert!(transcript_page_matches_head(None, 9));
    assert!(transcript_page_matches_head(Some(9), 9));
    assert!(!transcript_page_matches_head(Some(8), 9));
    assert!(!transcript_page_matches_head(Some(10), 9));

    assert_eq!(transcript_page_end(2, 2, 7, 2), Some(4));
    assert_eq!(transcript_page_end(2, 2, 7, 5), Some(7));
    assert_eq!(transcript_page_end(2, 4, 7, 32), Some(7));
    assert_eq!(
        transcript_page_end(2, u64::MAX - 1, u64::MAX, 32),
        Some(u64::MAX)
    );
    assert_eq!(transcript_page_end(2, 1, 7, 2), None);
    assert_eq!(transcript_page_end(2, 7, 7, 2), None);
}

#[test]
fn the_first_page_of_a_turn_keeps_its_queued_owner_message() {
    assert!(transcript_page_includes_message(2, 2, 4, 2));
    assert!(transcript_page_includes_message(2, 2, 4, 1));
    assert!(transcript_page_includes_message(2, 2, 4, 4));
    assert!(!transcript_page_includes_message(2, 2, 4, 5));
    assert!(!transcript_page_includes_message(2, 4, 6, 2));
    assert!(!transcript_page_includes_message(2, 4, 6, 4));
    assert!(transcript_page_includes_message(2, 4, 6, 5));

    assert_eq!(transcript_page_successor(3, 4, 6, Some(7)), Some((3, 4)));
    assert_eq!(transcript_page_successor(3, 4, 6, None), Some((3, 4)));
    assert_eq!(transcript_page_successor(3, 6, 6, Some(7)), Some((7, 6)));
    assert_eq!(transcript_page_successor(3, 6, 6, None), None);
}
