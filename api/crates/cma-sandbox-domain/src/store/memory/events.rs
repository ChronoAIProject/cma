use crate::store::{PageRequest, SandboxStoreError};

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
    PageRequest::new(limit, None)?;
    Ok(events
        .into_iter()
        .flatten()
        .filter(|event| sequence(event) > after)
        .take(usize::from(limit))
        .cloned()
        .collect())
}

/// A retained history starts at one and never wraps at the final sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_sequence_rule(count, result)))]
pub fn next_event_sequence(count: u64) -> Result<u64, SandboxStoreError> {
    count
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)
}
