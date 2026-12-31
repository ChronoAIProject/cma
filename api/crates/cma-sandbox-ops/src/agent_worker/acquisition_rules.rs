//! Backoff updates selected from the original acquisition result.
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acquisition_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AcquisitionBackoffUpdate<T> {
    Clear,
    RecordObserved(T),
    ReadAfterStale,
    Keep,
}

// Rule — A grant clears backoff. Stale acquisition keeps the exact earlier sample or schedules a fresh read. Other results keep backoff.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures acquisition_backoff_update_rule(result, before, update)))]
pub fn acquisition_backoff_update<T, A>(
    result: &Result<Option<A>, OwnershipError>,
    before: Option<T>,
) -> AcquisitionBackoffUpdate<T> {
    match result {
        Ok(Some(_)) => AcquisitionBackoffUpdate::Clear,
        Err(OwnershipError::Stale) => match before {
            Some(work) => AcquisitionBackoffUpdate::RecordObserved(work),
            None => AcquisitionBackoffUpdate::ReadAfterStale,
        },
        _ => AcquisitionBackoffUpdate::Keep,
    }
}
