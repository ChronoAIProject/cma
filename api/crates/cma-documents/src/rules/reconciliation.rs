use super::DocumentError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TombstoneSnapshot<'a> {
    pub id: &'a str,
    pub owner_hash: &'a str,
    pub request_hash: &'a str,
    pub expected_revision: u64,
    pub deleted_revision: u64,
    pub deleted_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeletionMarkerCheck {
    pending: (),
}

/// Rule — Read the matching marker only after observing the entire original tombstone.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_snapshot_result(prior, observed, result)))]
pub fn tombstone_snapshot(
    prior: TombstoneSnapshot<'_>,
    observed: Option<TombstoneSnapshot<'_>>,
) -> Result<DeletionMarkerCheck, DocumentError> {
    let Some(observed) = observed else {
        return Err(DocumentError::Unavailable);
    };
    if prior.id == observed.id
        && prior.owner_hash == observed.owner_hash
        && prior.request_hash == observed.request_hash
        && prior.expected_revision == observed.expected_revision
        && prior.deleted_revision == observed.deleted_revision
        && prior.deleted_at == observed.deleted_at
    {
        Ok(DeletionMarkerCheck { pending: () })
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — An uncertain delete succeeds only with an exact marker in the same snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirm_deletion_marker_result(exact, result)))]
pub fn confirm_deletion_marker(
    _tombstone: DeletionMarkerCheck,
    exact: bool,
) -> Result<bool, DocumentError> {
    if exact {
        Ok(true)
    } else {
        Err(DocumentError::Unavailable)
    }
}
