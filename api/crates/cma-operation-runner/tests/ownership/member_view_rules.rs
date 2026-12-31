use cma_operation_runner::agent_ownership::member_view_rules::{
    named_members_are_live, observed_name_is_valid, owner_row_counts, page_is_full,
};

#[test]
fn a_name_is_present_bounded_and_printable() {
    assert!(observed_name_is_valid(1, 128, false));
    assert!(observed_name_is_valid(128, 128, false));
    assert!(!observed_name_is_valid(0, 128, false));
    assert!(!observed_name_is_valid(129, 128, false));
    assert!(!observed_name_is_valid(5, 128, true));
}

#[test]
fn a_page_ends_at_its_limit() {
    assert!(!page_is_full(15, 16));
    assert!(page_is_full(16, 16));
    assert!(page_is_full(0, 0));
}

#[test]
fn every_named_member_needs_one_readable_row() {
    assert!(named_members_are_live(2, 2, 2));
    assert!(named_members_are_live(1, 1, 1));
    assert!(!named_members_are_live(1, 1, 2));
    assert!(!named_members_are_live(3, 2, 2));
    assert!(!named_members_are_live(2, 1, 2));
}

#[test]
fn an_owner_row_counts_once_for_a_requested_sandbox() {
    assert!(owner_row_counts(true, false));
    assert!(!owner_row_counts(false, false));
    assert!(!owner_row_counts(true, true));
}
