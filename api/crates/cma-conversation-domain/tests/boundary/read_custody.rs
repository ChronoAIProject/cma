use cma_conversation_domain::read_custody::{
    extends_kept_window, falls_back_to_durable_reads, may_review_outside_approval, row_source,
    valid_unbound_response, RowSource,
};

#[test]
fn only_the_owner_reviews_an_outside_approval() {
    assert!(may_review_outside_approval(true, true));
    assert!(!may_review_outside_approval(false, true));
    assert!(!may_review_outside_approval(true, false));
    assert!(!may_review_outside_approval(false, false));
}

#[test]
fn only_the_owner_goes_on_with_durable_reads() {
    assert!(falls_back_to_durable_reads(true, true));
    assert!(!falls_back_to_durable_reads(false, true));
    assert!(!falls_back_to_durable_reads(true, false));
    assert!(!falls_back_to_durable_reads(false, false));
}

#[test]
fn a_complete_copy_is_never_reopened() {
    assert_eq!(row_source(true, true), RowSource::Held);
    assert_eq!(row_source(true, false), RowSource::Held);
    assert_eq!(row_source(false, true), RowSource::Refuse);
    assert_eq!(row_source(false, false), RowSource::Reopen);
}

#[test]
fn a_window_grows_to_the_head() {
    assert!(extends_kept_window(Some(0), 1));
    assert!(!extends_kept_window(Some(4), 4));
    assert!(!extends_kept_window(Some(5), 4));
    assert!(!extends_kept_window(None, u64::MAX));
}

#[test]
fn a_response_without_a_turn_is_empty() {
    assert!(valid_unbound_response(false, 0));
    assert!(!valid_unbound_response(false, 1));
    assert!(valid_unbound_response(true, 0));
    assert!(valid_unbound_response(true, 201));
}
