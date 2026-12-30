verus! {

pub open spec fn event_page_limit_result(requested: u16, maximum: u16, accepted: bool) -> bool {
    accepted == (1 <= requested <= maximum)
}

pub open spec fn event_page_count_result(head: u64, after: u64, limit: u16, result: Option<u64>) -> bool {
    &&& (result is None) == (head < after)
    &&& result is Some ==> {
        let count = result->0 as int;
        let remaining = head as int - after as int;
        &&& count <= limit as int
        &&& count <= remaining
        &&& (count == limit as int || count == remaining)
    }
}

pub open spec fn event_row_result(
    first: u64, offset: u64, expected_id: &str, observed_id: &str, observed_sequence: u64,
    result: Result<(), EventRowError>,
) -> bool {
    let sequence = first as int + offset as int;
    let within_range = sequence <= u64::MAX as int;
    let matches_row = expected_id@ == observed_id@ && observed_sequence as int == sequence;
    &&& (result == Err(EventRowError::SequenceOverflow)) == !within_range
    &&& (result == Err(EventRowError::Noncontiguous)) == (within_range && !matches_row)
    &&& (result == Ok(())) == (within_range && matches_row)
}

pub open spec fn event_history_count_result(actual: usize, expected: usize, matches: bool) -> bool {
    matches == (actual == expected)
}

pub open spec fn event_readback_index_result(sequence: u64, rows: usize, index: Option<usize>) -> bool {
    &&& (index is Some) == (1 <= sequence as int <= rows as int)
    &&& index is Some ==> (index->0 as int) + 1 == sequence as int
}
}
