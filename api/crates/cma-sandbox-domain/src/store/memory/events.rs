use crate::store::{check_store_page_limit, SandboxStoreError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("events_spec.rs");

pub fn bounded_events<T: Clone>(
    events: Option<&[T]>,
    after: u64,
    limit: u16,
    sequence: impl Fn(&T) -> u64,
) -> Result<Vec<T>, SandboxStoreError> {
    let limit = check_store_page_limit(limit)?;
    Ok(events
        .into_iter()
        .flatten()
        .filter(|event| event_is_after(sequence(event), after))
        .take(limit)
        .cloned()
        .collect())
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
