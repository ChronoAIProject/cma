use cma_core_store::sandbox_storage::event_reads::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_event_history_step() {
    let first = event_history_step(0, 1, 2);
    let last = event_history_step(1, 2, 2);
    let gap = event_history_step(0, 2, 2);
    let again = event_history_step(1, 1, 2);
    let past = event_history_step(2, 3, 2);
    let outside = event_history_step(u64::MAX, 0, u64::MAX);
    assert(first == Some(1u64) && last == Some(2u64) && gap is None && again is None && past is None && outside is None); // checks event_history_step_rule with event_reads_client::check_event_history_step in event_reads::a_history_takes_only_the_next_sequence_within_its_head
}

pub fn check_event_head_reached() {
    let whole = event_head_reached(2, 2);
    let short = event_head_reached(1, 2);
    let long = event_head_reached(3, 2);
    assert(whole && !short && !long); // checks event_head_reached_rule with event_reads_client::check_event_head_reached in event_reads::only_the_exact_head_is_reached
}

pub fn check_event_page_limit() {
    let none = event_page_limit(0, 100);
    let one = event_page_limit(1, 100);
    let largest = event_page_limit(100, 100);
    let above = event_page_limit(101, 100);
    assert(!none && one && largest && !above); // checks event_page_limit_rule with event_reads_client::check_event_page_limit in event_reads::a_page_asks_for_one_row_up_to_the_largest_page
}

pub fn check_event_page_length() {
    let rest = event_page_length(1, 3, 10);
    let full = event_page_length(1, 30, 10);
    let end = event_page_length(3, 3, 10);
    let beyond = event_page_length(u64::MAX, 3, 10);
    assert(rest == 2 && full == 10 && end == 0 && beyond == 0); // checks event_page_length_rule with event_reads_client::check_event_page_length in event_reads::a_page_holds_the_rows_up_to_its_limit_or_the_head
}

pub fn check_event_page_row() {
    let first = event_page_row(4, 0, 5);
    let second = event_page_row(4, 1, 6);
    let gap = event_page_row(4, 0, 6);
    let again = event_page_row(4, 1, 5);
    let outside = event_page_row(u64::MAX, 0, 0);
    assert(first && second && !gap && !again && !outside); // checks event_page_row_rule with event_reads_client::check_event_page_row in event_reads::a_page_refuses_a_missing_a_repeated_and_an_extra_row
}

}
