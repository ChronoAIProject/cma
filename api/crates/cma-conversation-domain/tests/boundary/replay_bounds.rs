use cma_conversation_domain::replay_bounds::{
    log_page_next, replay_is_complete, replay_row_count, replay_row_fits, replay_suffix_start,
    replay_turn_start, valid_replay_limit, MAX_REPLAY_BYTES,
};

#[test]
fn a_replay_reads_a_bounded_interval_up_to_the_head() {
    assert!(!valid_replay_limit(0));
    assert!(valid_replay_limit(1));
    assert!(valid_replay_limit(200));
    assert!(!valid_replay_limit(201));

    assert_eq!(replay_row_count(4, 7, 9, 200), Some(3));
    assert_eq!(replay_row_count(4, 9, 9, 2), Some(2));
    assert_eq!(replay_row_count(9, 9, 9, 200), Some(0));
    assert_eq!(replay_row_count(0, u64::MAX, u64::MAX, 200), Some(200));
    assert_eq!(replay_row_count(8, 7, 9, 200), None);
    assert_eq!(replay_row_count(4, 10, 9, 200), None);

    assert_eq!(replay_suffix_start(9, 4), 5);
    assert_eq!(replay_suffix_start(4, 4), 0);
    assert_eq!(replay_suffix_start(3, 4), 0);
}

#[test]
fn a_complete_replay_includes_the_row_before_it() {
    assert!(replay_is_complete(0, 3, 3));
    assert!(replay_is_complete(4, 3, 4));
    assert!(replay_is_complete(4, 0, 1));
    assert!(!replay_is_complete(4, 3, 3));
    assert!(!replay_is_complete(0, 3, 4));
}

#[test]
fn replayed_rows_share_one_byte_limit() {
    assert!(replay_row_fits(0, MAX_REPLAY_BYTES));
    assert!(replay_row_fits(MAX_REPLAY_BYTES - 1, 1));
    assert!(!replay_row_fits(MAX_REPLAY_BYTES, 1));
    assert!(!replay_row_fits(1, usize::MAX));
}

#[test]
fn a_log_page_continues_until_the_head() {
    assert_eq!(log_page_next(Some(5), 2, 9, 200), Some(5));
    assert_eq!(log_page_next(Some(9), 2, 9, 2), Some(9));
    assert_eq!(log_page_next(Some(9), 2, 9, 200), None);
    assert_eq!(log_page_next(None, 0, 9, 200), None);
}

#[test]
fn the_active_turn_is_read_from_the_row_before_it() {
    assert_eq!(replay_turn_start(1, 9), Some(0));
    assert_eq!(replay_turn_start(9, 9), Some(8));
    assert_eq!(replay_turn_start(0, 9), None);
    assert_eq!(replay_turn_start(10, 9), None);
}
