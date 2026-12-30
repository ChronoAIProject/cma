use super::DocumentError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reclamation_review_spec.rs");

/// Rule — An entry error wins over a candidate, and a candidate consumes exactly its stored value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_entry_result(error, candidate, result)))]
pub fn reclamation_entry<T>(
    error: Option<DocumentError>,
    candidate: Option<T>,
) -> Result<Option<T>, DocumentError> {
    match error {
        Some(error) => Err(error),
        None => Ok(candidate),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReclamationStep<K> {
    Resolve(K),
    Repair(K, DocumentError),
}

/// Rule — Resolve a successful step or repair the very row that failed, using its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_step_result(key, outcome, result)))]
pub fn reclamation_step<K>(key: K, outcome: Result<(), DocumentError>) -> ReclamationStep<K> {
    match outcome {
        Ok(()) => ReclamationStep::Resolve(key),
        Err(error) => ReclamationStep::Repair(key, error),
    }
}

/// Rule — Advance discovery from input order, independently of claim completion order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_last_result(entries@, result)))]
pub fn reclamation_last<T>(entries: &[T]) -> Option<&T> {
    if entries.is_empty() {
        None
    } else {
        Some(&entries[entries.len() - 1])
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReclamationDelete<A, D> {
    Settle(A),
    Defer {
        reason: DocumentError,
        delay: Option<D>,
    },
}

/// Rule — Settle only the exact acknowledgement. Every deletion failure defers with its original delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_delete_result(observed, result)))]
pub fn reclamation_delete<A, D>(
    observed: Result<A, (DocumentError, Option<D>)>,
) -> ReclamationDelete<A, D> {
    match observed {
        Ok(receipt) => ReclamationDelete::Settle(receipt),
        Err((reason, delay)) => ReclamationDelete::Defer { reason, delay },
    }
}

/// Rule — Advance from the row whose effect or repair completed. A pending retry halts the page there.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_effect_progress_result(key, recorded, retry, result)))]
pub fn reclamation_effect_progress<K>(
    key: K,
    recorded: Result<(), DocumentError>,
    retry: bool,
) -> Result<(K, bool), DocumentError> {
    recorded?;
    Ok((key, !retry))
}
