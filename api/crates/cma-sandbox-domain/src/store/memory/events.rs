use crate::store::{check_store_page_limit, SandboxStoreError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("events_spec.rs");

// formal: core — Check the page size before any event is read, then take that many. | store::pagination::check_store_page_limit
pub fn bounded_events<T: Clone>(
    events: Option<&[T]>,
    after: u64,
    limit: u16,
    sequence: impl Fn(&T) -> u64,
) -> Result<Vec<T>, SandboxStoreError> {
    let limit = check_store_page_limit(limit)?;
    let newer = events_after(events.unwrap_or_default(), after, sequence);
    Ok(newer.take(limit).cloned().collect())
}

// formal: core — Ask for one event after the other, in their order. | store::memory::events::event_is_after
fn events_after<'a, T>(
    events: &'a [T],
    after: u64,
    sequence: impl Fn(&T) -> u64 + 'a,
) -> impl Iterator<Item = &'a T> + 'a {
    events
        .iter()
        .filter(move |event| event_is_after(sequence(event), after))
}

/// The retained sequence at the cursor has already been read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_after_rule(sequence, after, result)))]
pub fn event_is_after(sequence: u64, after: u64) -> bool {
    sequence > after
}

/// A retained history starts at one and never wraps at the final sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_sequence_rule(count, result)))]
pub fn next_event_sequence(count: u64) -> Result<u64, SandboxStoreError> {
    count
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)
}

/// A missing parent wins over any sequence error, including an unrepresentable row count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_event_append_rule(parent_exists, count, result)))]
pub fn sandbox_event_sequence(
    parent_exists: bool,
    count: Option<u64>,
) -> Result<u64, SandboxStoreError> {
    if !parent_exists {
        return Err(SandboxStoreError::NotFound);
    }
    next_event_sequence(count.ok_or(SandboxStoreError::SequenceConflict)?)
}

/// Maintenance checks the sequence first. Reconciliation checks the Agent first.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedStream {
    AgentMaintenance,
    SandboxMaintenance,
    AgentReconciliation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryFault {
    Sequence,
    ForeignAgent,
    ForeignSandbox,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_fault_error_rule(fault, result)))]
pub fn history_fault_error(fault: HistoryFault) -> SandboxStoreError {
    match fault {
        HistoryFault::Sequence => SandboxStoreError::SequenceConflict,
        HistoryFault::ForeignAgent => {
            SandboxStoreError::Corrupt("stored Agent log disagrees with its Agent".to_owned())
        }
        HistoryFault::ForeignSandbox => {
            SandboxStoreError::Corrupt("stored Sandbox event disagrees with its Sandbox".to_owned())
        }
    }
}

/// Validate the row's one-based sequence and parent against the selected stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_entry_rule(stream, index, sequence, parent, stored, result)))]
pub fn check_retained_entry(
    stream: RetainedStream,
    index: Option<u64>,
    sequence: u64,
    parent: &str,
    stored: &str,
) -> Result<(), HistoryFault> {
    if matches!(stream, RetainedStream::AgentReconciliation) && stored != parent {
        return Err(HistoryFault::ForeignAgent);
    }
    let Ok(expected) = next_event_sequence(index.ok_or(HistoryFault::Sequence)?) else {
        return Err(HistoryFault::Sequence);
    };
    if sequence != expected {
        return Err(HistoryFault::Sequence);
    }
    if stored != parent {
        return Err(match stream {
            RetainedStream::SandboxMaintenance => HistoryFault::ForeignSandbox,
            _ => HistoryFault::ForeignAgent,
        });
    }
    Ok(())
}
