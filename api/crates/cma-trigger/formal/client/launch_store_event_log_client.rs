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
}
