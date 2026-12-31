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

pub open spec fn event_field_view(field: EventField<'_>) -> (Option<Seq<char>>, Option<u64>) {
    match field {
        EventField::Absent => (None, None),
        EventField::Text(text) => (Some(text@), None),
        EventField::Number(number) => (None, Some(number)),
    }
}

pub open spec fn event_readback_result(
    observed: EventReadback<'_>, expected: EventReadback<'_>, matches: bool,
) -> bool {
    matches == (
        observed.launch_id@ == expected.launch_id@
        && observed.sequence == expected.sequence
        && observed.appended_at@ == expected.appended_at@
        && observed.kind == expected.kind
        && (forall|i: int| 0 <= i < 5 ==>
            event_field_view(#[trigger] observed.payload@[i]) == event_field_view(expected.payload@[i]))
    )
}

pub open spec fn event_history_head_result(head: u64, count: Option<usize>) -> bool {
    &&& (count is Some) == (head as int <= usize::MAX as int)
    &&& count is Some ==> count->0 as int == head as int
}

pub open spec fn owned_event_head_result<E>(
    observed: Option<u64>, missing: E, result: Result<u64, E>,
) -> bool {
    &&& observed is Some ==> result == Ok(observed->0)
    &&& observed is None ==> result == Err(missing)
}
}
