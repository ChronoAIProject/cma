use cma_conversation_domain::transcript_rows::{
    inside_transcript_window, transcript_creation, transcript_matches_conversation,
    transcript_window_end, valid_open_window, valid_transcript_owner, valid_transcript_row,
    valid_transcript_turn, valid_window_owner, TranscriptCreation,
};

#[test]
fn rows_are_ordered_dated_and_bounded() {
    assert!(valid_transcript_row(true, true, 4, 9, Some(9)));
    assert!(valid_transcript_row(true, true, 4, 9, None));
    assert!(!valid_transcript_row(true, true, 4, 10, Some(9)));
    assert!(!valid_transcript_row(true, true, 9, 9, None));
    assert!(!valid_transcript_row(true, true, 0, 0, None));
    assert!(!valid_transcript_row(false, true, 4, 9, None));
    assert!(!valid_transcript_row(true, false, 4, 9, None));
}

#[test]
fn an_agent_is_created_once_by_its_first_row() {
    use TranscriptCreation::{Accept, Duplicate, Foreign};
    assert_eq!(transcript_creation(1, true, false), Accept);
    assert_eq!(transcript_creation(1, true, true), Duplicate);
    assert_eq!(transcript_creation(2, true, false), Foreign);
    assert_eq!(transcript_creation(1, false, false), Foreign);
    assert_eq!(transcript_creation(1, false, true), Foreign);
}

#[test]
fn turns_open_once_in_order_with_one_owner_message() {
    assert!(valid_transcript_turn(false, None, 1));
    assert!(valid_transcript_turn(false, Some(3), 4));
    assert!(!valid_transcript_turn(true, Some(3), 4));
    assert!(!valid_transcript_turn(false, Some(3), 3));
    assert!(!valid_transcript_turn(false, None, 0));

    assert!(valid_transcript_owner(false, false, false));
    assert!(!valid_transcript_owner(false, true, false));
    assert!(!valid_transcript_owner(false, false, true));
    assert!(valid_transcript_owner(true, true, true));
}

#[test]
fn a_transcript_ends_in_the_conversation_of_the_agent() {
    let logged = Some(("native", 2));
    assert!(transcript_matches_conversation(None, None, None));
    assert!(transcript_matches_conversation(
        Some("native"),
        Some(2),
        logged
    ));
    for (held, generation, logged) in [
        (Some("native"), Some(3), logged),
        (Some("other"), Some(2), logged),
        (Some("native"), Some(2), None),
        (Some("native"), None, logged),
        (None, Some(2), logged),
        (None, None, logged),
        (None, Some(2), None),
        (Some("native"), None, None),
    ] {
        assert!(!transcript_matches_conversation(held, generation, logged));
    }
}

#[test]
fn a_window_holds_its_owner_and_ends_at_its_terminal_row() {
    assert!(valid_window_owner(7, 5, Some(5)));
    assert!(!valid_window_owner(7, 5, Some(4)));
    assert!(!valid_window_owner(7, 7, Some(7)));
    assert!(valid_window_owner(7, 8, None));
    assert!(!valid_window_owner(7, 7, None));

    assert_eq!(transcript_window_end(7, 8, Some(12), 20), Some(12));
    assert_eq!(transcript_window_end(7, 8, None, 20), Some(21));
    assert_eq!(transcript_window_end(7, 8, None, u64::MAX), Some(u64::MAX));
    assert_eq!(transcript_window_end(7, 8, Some(8), 20), None);
    assert_eq!(transcript_window_end(7, 5, Some(7), 20), None);

    assert!(inside_transcript_window(7, 8, 9));
    assert!(!inside_transcript_window(7, 7, 9));
    assert!(!inside_transcript_window(7, 9, 9));

    assert!(valid_open_window(7, 20, 20, Some(7)));
    assert!(!valid_open_window(7, 20, 20, Some(9)));
    assert!(!valid_open_window(7, 20, 20, None));
    assert!(valid_open_window(7, 19, 20, None));
}
