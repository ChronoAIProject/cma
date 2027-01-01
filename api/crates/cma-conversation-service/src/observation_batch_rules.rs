//! Classify one timed Store read without changing the returned records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_batch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationBatchFailure {
    Incomplete,
    StoreError,
    Deadline,
}

// Rule — A completed Store answer supplies the exact records only at the requested cardinality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_batch_rule(expected, &observed, &result)))]
pub fn observation_batch<Record, StoreError, Deadline>(
    expected: usize,
    observed: Result<Result<Vec<Record>, StoreError>, Deadline>,
) -> Result<Vec<Record>, ObservationBatchFailure> {
    match observed {
        Err(_) => Err(ObservationBatchFailure::Deadline),
        Ok(Err(_)) => Err(ObservationBatchFailure::StoreError),
        Ok(Ok(records)) if records.len() == expected => Ok(records),
        Ok(Ok(_)) => Err(ObservationBatchFailure::Incomplete),
    }
}
