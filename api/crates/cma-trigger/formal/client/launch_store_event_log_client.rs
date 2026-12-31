use cma_trigger::launch_store_event_log_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_event_page_limit(requested: u16, maximum: u16) {
    let accepted = event_page_limit_valid(requested, maximum);
    assert(accepted ==> requested > 0 && requested <= maximum);
    let maximum_allowed = event_page_limit_valid(200, 200);
    assert(maximum_allowed); // checks event_page_limit_result with check_event_page_limit in launch_event_page_bounds_preserve_the_limit_and_cursor
    let empty_limit = event_page_limit_valid(0, 200);
    assert(!empty_limit);
    let oversize = event_page_limit_valid(201, 200);
    assert(!oversize);
}

pub fn check_event_page_count(head: u64, after: u64, limit: u16) {
    let count = event_page_count(head, after, limit);
    if let Some(value) = count {
        assert(value as int <= limit as int && value as int <= head as int - after as int);
    }
    let bounded = event_page_count(17, 10, 3);
    assert(bounded == Some(3)); // checks event_page_count_result with check_event_page_count in launch_event_page_bounds_preserve_the_limit_and_cursor
    let empty = event_page_count(17, 17, 3);
    assert(empty == Some(0));
    let beyond = event_page_count(17, 18, 3);
    assert(beyond is None);
}

pub fn check_event_row_identity(expected: &str, observed: &str, first: u64, offset: u64, sequence: u64) {
    let result = check_event_row(first, offset, expected, observed, sequence);
    assert(result == Ok(()) ==> expected@ == observed@ && sequence as int == first as int + offset as int);
    let overflow = check_event_row(u64::MAX, 1, "lch_one", "lch_other", 0);
    assert(overflow == Err(EventRowError::SequenceOverflow));
    assert("lch_one"@ != "lch_other"@) by(compute);
    let foreign = check_event_row(8, 2, "lch_one", "lch_other", 10);
    assert(foreign == Err(EventRowError::Noncontiguous)); // checks event_row_result with check_event_row_identity in launch_event_rows_preserve_identity_and_gap_refusals
    let correct = check_event_row(8, 2, "lch_one", "lch_one", 10);
    assert(correct == Ok(()));
}

pub fn check_event_history_count(actual: usize, expected: usize) {
    let matches = event_history_count_matches(actual, expected);
    assert(matches ==> actual == expected);
    let exact = event_history_count_matches(4, 4);
    assert(exact); // checks event_history_count_result with check_event_history_count in launch_event_readback_requires_complete_retained_positions
    let missing = event_history_count_matches(3, 4);
    assert(!missing);
    let orphan = event_history_count_matches(5, 4);
    assert(!orphan);
}

pub fn check_event_readback_index(sequence: u64, rows: usize) {
    let index = event_readback_index(sequence, rows);
    if let Some(position) = index {
        assert(1 <= sequence as int <= rows as int && position as int + 1 == sequence as int);
    }
    let final_row = event_readback_index(4, 4);
    assert(final_row == Some(3)); // checks event_readback_index_result with check_event_readback_index in launch_event_readback_requires_complete_retained_positions
    let beyond = event_readback_index(5, 4);
    assert(beyond is None);
    let zero = event_readback_index(0, 4);
    assert(zero is None);
}

pub fn check_event_readback(observed: EventReadback<'_>, expected: EventReadback<'_>) {
    let matches = event_readback_matches(observed, expected);
    assert(matches ==> observed.launch_id@ == expected.launch_id@
        && observed.sequence == expected.sequence
        && observed.appended_at@ == expected.appended_at@
        && observed.kind == expected.kind);
    assert(matches ==> forall|i: int| 0 <= i < 5 ==>
        event_field_view(#[trigger] observed.payload@[i]) == event_field_view(expected.payload@[i]));

    let exact = event_readback_matches(
        EventReadback {
            launch_id: "lch_demo", sequence: 3, appended_at: "date", kind: 2,
            payload: [EventField::Number(7), EventField::Absent, EventField::Absent, EventField::Absent, EventField::Absent],
        },
        EventReadback {
            launch_id: "lch_demo", sequence: 3, appended_at: "date", kind: 2,
            payload: [EventField::Number(7), EventField::Absent, EventField::Absent, EventField::Absent, EventField::Absent],
        },
    );
    assert(exact); // checks event_readback_result with check_event_readback in launch_event_readback_compares_every_projected_field
    let foreign = event_readback_matches(
        EventReadback {
            launch_id: "lch_demo", sequence: 3, appended_at: "date", kind: 2,
            payload: [EventField::Number(7), EventField::Absent, EventField::Absent, EventField::Absent, EventField::Absent],
        },
        EventReadback {
            launch_id: "lch_demo", sequence: 3, appended_at: "date", kind: 3,
            payload: [EventField::Number(7), EventField::Absent, EventField::Absent, EventField::Absent, EventField::Absent],
        },
    );
    assert(!foreign);
}

pub fn check_event_history_head(head: u64) {
    let count = event_history_head_count(head);
    if let Some(length) = count {
        assert(length as int == head as int);
    }
    let exact = event_history_head_count(usize::MAX as u64);
    assert(exact == Some(usize::MAX)); // checks event_history_head_result with check_event_history_head in launch_event_readback_requires_complete_retained_positions
    let zero = event_history_head_count(0);
    assert(zero == Some(0));
}

pub fn check_owned_event_head(head: u64) {
    let absent = require_owned_event_head(None, 19u8);
    assert(absent == Err(19u8)); // checks owned_event_head_result with check_owned_event_head in launch_event_page_bounds_preserve_the_limit_and_cursor
    let empty = require_owned_event_head(Some(0), 19u8);
    assert(empty == Ok(0));
    let exact = require_owned_event_head(Some(head), 19u8);
    assert(exact == Ok(head));
}
}
