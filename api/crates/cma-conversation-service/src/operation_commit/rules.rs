//! Preserve the original comparison and admission boundaries around the guarded Agent write.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationWrite<T, E> {
    Dispatch(T),
    Retry,
    Refuse(E),
}

// Rule — Dispatch the prepared operation, retry a write conflict, or return the exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_write_retry_rule(observed, result)))]
pub fn operation_write_retry<T, E>(observed: Result<T, Option<E>>) -> OperationWrite<T, E> {
    match observed {
        Ok(prepared) => OperationWrite::Dispatch(prepared),
        Err(None) => OperationWrite::Retry,
        Err(Some(error)) => OperationWrite::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    Advance(u64),
    Preserve(u64),
    Overflow,
}

// Rule — A transition that already changed the revision keeps it and its timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_revision_rule(current, proposed, result)))]
pub fn operation_revision(current: u64, proposed: u64) -> Revision {
    if proposed != current {
        return Revision::Preserve(proposed);
    }
    match current.checked_add(1) {
        Some(revision) => Revision::Advance(revision),
        None => Revision::Overflow,
    }
}

// Rule — The final sequence includes exactly the count of newly appended entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_last_sequence_rule(previous, count, result)))]
pub fn operation_last_sequence(previous: u64, count: usize) -> Option<u64> {
    previous.checked_add(count as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OperationFences<S, C, E, T> {
    pub settings: Option<S>,
    pub command: Option<C>,
    pub execution: Option<E>,
    pub trigger: Option<T>,
}

// Rule — Only an admission can carry the original settings, command, execution and trigger fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_fences_rule(admission, observed, result)))]
pub fn operation_fences<G, S, C, E, T>(
    admission: Option<&G>,
    observed: OperationFences<S, C, E, T>,
) -> OperationFences<S, C, E, T> {
    match admission {
        Some(_) => observed,
        None => OperationFences {
            settings: None,
            command: None,
            execution: None,
            trigger: None,
        },
    }
}
