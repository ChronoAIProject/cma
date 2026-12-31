//! Which events an append may write, and the sequence each of them takes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventBatch {
    Empty,
    One,
    Many,
}

/// Rule — A batch is empty, a single event or several events, by its exact length.
#[cfg_attr(verus_keep_ghost, verus_spec(batch => ensures event_batch_rule(count, batch)))]
pub fn event_batch(count: usize) -> EventBatch {
    match count {
        0 => EventBatch::Empty,
        1 => EventBatch::One,
        _ => EventBatch::Many,
    }
}

/// Rule — An event takes the first sequence plus its exact offset, or none when that leaves the range.
#[cfg_attr(verus_keep_ghost, verus_spec(sequence => ensures event_sequence_rule(first, offset, sequence)))]
pub fn event_sequence(first: u64, offset: u64) -> Option<u64> {
    first.checked_add(offset)
}

/// Rule — An append found its sequence taken exactly when one of its writes reports code 11000.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures duplicate_write_rule(codes@, taken)))]
pub fn duplicate_write_among(codes: &[i32]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= codes@.len(),
            forall |seen: int| 0 <= seen < index ==> #[trigger] codes@[seen] != 11_000,
        decreases codes@.len() - index
    ))]
    while index < codes.len() {
        if codes[index] == 11_000 {
            return true;
        }
        index += 1;
    }
    false
}

/// One event as the grant append reads it. Only a service access revision has a revised scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantEvent<S, K> {
    AccessRevised(S),
    Other(K),
}

/// Rule — Only a service access revision may use the grant append. Any other event is returned as it was.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures grant_event_admitted_rule(event, admitted)))]
pub fn grant_event_admitted<S, K>(event: GrantEvent<S, K>) -> Result<S, GrantEvent<S, K>> {
    match event {
        GrantEvent::AccessRevised(scope) => Ok(scope),
        refused => Err(refused),
    }
}
