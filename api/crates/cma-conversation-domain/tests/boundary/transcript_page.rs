#[test]
fn transcript_pages_require_complete_increasing_bounds() {
    use cma_conversation_domain::transcript_page::valid_transcript_page;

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
