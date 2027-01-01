//! Decide when an inspection is parked, and how the commit of a park ends.
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::OwnershipError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A written park after its commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParkedCommit<I, E> {
    Stored(I),
    /// The server may have stored the park.
    Unknown {
        id: I,
        error: E,
    },
}

// Rule — An inspection is parked only while parking is enabled and every Agent has an owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_parking_rule(enabled, owned, result)))]
pub fn parking_owned(enabled: bool, owned: bool) -> bool {
    enabled && owned
}

// Rule — A confirmed commit stores the park and a known abort repeats it. An unknown commit keeps the park and its error for the read, and a failed one reports the converted error.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    requires resolution matches CommitResolution::Failed(error) ==> crate::rules::answers_one_result_to(failed, error),
    ensures inspection_park_commit_rule(id, resolution, failed, answer),
))]
pub fn park_committed<I, E, X, F: FnOnce(E) -> X>(
    id: I,
    resolution: CommitResolution<E>,
    failed: F,
) -> Result<Option<Option<ParkedCommit<I, E>>>, X> {
    match resolution {
        CommitResolution::Committed => Ok(Some(Some(ParkedCommit::Stored(id)))),
        CommitResolution::Retry(_) => Ok(None),
        CommitResolution::Unknown(error) => Ok(Some(Some(ParkedCommit::Unknown { id, error }))),
        CommitResolution::Failed(error) => Err(failed(error)),
    }
}

// Rule — After an unknown commit a replaced owner parked nothing, and a failed check is reported. The current owner parked only what is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires owned is Ok && !recorded ==> crate::rules::answers_one_result(unknown),
    ensures inspection_park_unknown_rule(owned, recorded, id, unknown, result),
))]
pub fn unknown_park<I, F: FnOnce() -> OwnershipError>(
    owned: Result<(), OwnershipError>,
    recorded: bool,
    id: I,
    unknown: F,
) -> Result<Option<I>, OwnershipError> {
    match owned {
        Err(OwnershipError::Stale) => Ok(None),
        Err(error) => Err(error),
        Ok(()) => {
            if recorded {
                Ok(Some(id))
            } else {
                Err(unknown())
            }
        }
    }
}
