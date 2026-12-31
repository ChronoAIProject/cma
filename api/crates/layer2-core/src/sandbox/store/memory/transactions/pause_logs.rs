#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_logs_spec.rs");

/// One appended log entry and its sequence number.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseLogEntry<'a, E> {
    pub sequence: u64,
    pub event: &'a E,
}

/// The exact append batch and the new Agent log head.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseLogAppend<'a, E> {
    pub last_sequence: u64,
    pub entries: Vec<PauseLogEntry<'a, E>>,
}

/// Keep interruption events in their execution order and end with the Paused status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_log_order_result(interrupted, first_message, status, result@)))]
pub fn pause_log_order<E>(interrupted: Option<E>, first_message: Option<E>, status: E) -> Vec<E> {
    let mut logs = Vec::with_capacity(3);
    if let Some(event) = interrupted {
        logs.push(event);
    }
    if let Some(event) = first_message {
        logs.push(event);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(logs@ =~= optional_pause_event(interrupted) + optional_pause_event(first_message));
    }
    logs.push(status);
    logs
}

/// Rule — Accept the exact Agent journal tail, using zero only for an absent journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_log_tail_result(observed, recorded, result)))]
pub fn pause_log_tail(observed: Option<u64>, recorded: u64) -> Option<u64> {
    let tail = observed.unwrap_or(0);
    if tail == recorded {
        Some(tail)
    } else {
        None
    }
}

/// Rule — The next Agent log sequence is one past the confirmed tail, without wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_log_successor_result(tail, result)))]
pub fn pause_log_successor(tail: u64) -> Option<u64> {
    tail.checked_add(1)
}

/// Number each entry in input order. Overflow refuses the entire append.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_log_append_result(stored, events@, result)))]
pub fn pause_log_append<E>(stored: u64, events: &[E]) -> Option<PauseLogAppend<'_, E>> {
    let mut entries = Vec::with_capacity(events.len());
    let mut last_sequence = stored;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(), entries@.len() == index,
            last_sequence as int == stored as int + index as int,
            forall |i: int| 0 <= i < index ==>
                pause_log_entry_result(stored, events@, i, #[trigger] entries@[i]),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        last_sequence = pause_log_successor(last_sequence)?;
        entries.push(PauseLogEntry {
            sequence: last_sequence,
            event: &events[index],
        });
        index += 1;
    }
    Some(PauseLogAppend {
        last_sequence,
        entries,
    })
}

#[cfg(test)]
#[test]
fn pause_log_append_keeps_event_order_and_refuses_overflow() {
    let events = ["interruption", "first message", "parked"];
    let append = pause_log_append(6, &events).unwrap();
    assert_eq!(append.last_sequence, 9);
    assert_eq!(
        append
            .entries
            .into_iter()
            .map(|entry| (entry.sequence, *entry.event))
            .collect::<Vec<_>>(),
        vec![(7, "interruption"), (8, "first message"), (9, "parked"),]
    );
    let empty = pause_log_append::<u8>(u64::MAX, &[]).unwrap();
    assert_eq!(empty.last_sequence, u64::MAX);
    assert!(empty.entries.is_empty());
    assert!(pause_log_append(u64::MAX - 1, &events[..2]).is_none());
}

#[cfg(test)]
#[test]
fn pause_log_order_keeps_optional_events_before_status() {
    assert_eq!(pause_log_order(Some(5), Some(7), 8), [5, 7, 8]);
    assert_eq!(pause_log_order(Some(5), None, 8), [5, 8]);
    assert_eq!(pause_log_order(None, Some(7), 8), [7, 8]);
    assert_eq!(pause_log_order(None, None, 8), [8]);
}
