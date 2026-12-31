//! Pagination decisions for retained Launch events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_store_event_log_rules_spec.rs");

// Rule — The page size must be positive and no larger than the configured maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_page_limit_result(requested, maximum, r)))]
pub fn event_page_limit_valid(requested: u16, maximum: u16) -> bool {
    0 < requested && requested <= maximum
}

// Rule — Reject a cursor beyond the retained head. Otherwise return the number
// of events after the cursor, bounded by the requested page size.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_page_count_result(head, after, limit, r)))]
pub fn event_page_count(head: u64, after: u64, limit: u16) -> Option<u64> {
    if after > head {
        return None;
    }
    Some((head - after).min(u64::from(limit)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EventRowError {
    SequenceOverflow,
    Noncontiguous,
}

// Rule — Refuse an unrepresentable expected sequence before comparing the stored row.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_row_result(first, offset, expected_id, observed_id, observed_sequence, r)))]
pub fn check_event_row(
    first: u64,
    offset: u64,
    expected_id: &str,
    observed_id: &str,
    observed_sequence: u64,
) -> Result<(), EventRowError> {
    let Some(expected_sequence) = first.checked_add(offset) else {
        return Err(EventRowError::SequenceOverflow);
    };
    if observed_id != expected_id || observed_sequence != expected_sequence {
        return Err(EventRowError::Noncontiguous);
    }
    Ok(())
}

// Rule — The filtered history contains exactly the number of rows it owes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_history_count_result(actual, expected, r)))]
pub fn event_history_count_matches(actual: usize, expected: usize) -> bool {
    actual == expected
}

// Rule — A retained sequence selects its zero-based row only when that row exists.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_readback_index_result(sequence, rows, r)))]
pub fn event_readback_index(sequence: u64, rows: usize) -> Option<usize> {
    if sequence == 0 || sequence > rows as u64 {
        return None;
    }
    Some((sequence - 1) as usize)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum EventField<'a> {
    Absent,
    Text(&'a str),
    Number(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EventReadback<'a> {
    pub launch_id: &'a str,
    pub sequence: u64,
    pub appended_at: &'a str,
    pub kind: u8,
    pub payload: [EventField<'a>; 5],
}

// Rule — A readback event must carry the exact same aggregate identity, sequence, time, and payload.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_readback_result(observed, expected, r)))]
pub fn event_readback_matches(observed: EventReadback<'_>, expected: EventReadback<'_>) -> bool {
    if observed.launch_id != expected.launch_id
        || observed.sequence != expected.sequence
        || observed.appended_at != expected.appended_at
        || observed.kind != expected.kind
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 5,
            forall|i: int| 0 <= i < index ==> event_field_view(#[trigger] observed.payload@[i]) == event_field_view(expected.payload@[i]),
        decreases 5 - index
    ))]
    while index < 5 {
        let matches = match (observed.payload[index], expected.payload[index]) {
            (EventField::Absent, EventField::Absent) => true,
            (EventField::Text(actual), EventField::Text(expected)) => actual == expected,
            (EventField::Number(actual), EventField::Number(expected)) => actual == expected,
            _ => false,
        };
        if !matches {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_history_head_result(head, r)))]
pub fn event_history_head_count(head: u64) -> Option<usize> {
    let count = head as usize;
    if count as u64 == head {
        Some(count)
    } else {
        None
    }
}


// Rule — Preserve the exact retained event head or refuse a missing owned Launch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_event_head_result(observed, missing, result)))]
pub fn require_owned_event_head<E>(observed: Option<u64>, missing: E) -> Result<u64, E> {
    match observed {
        Some(head) => Ok(head),
        None => Err(missing),
    }
}
