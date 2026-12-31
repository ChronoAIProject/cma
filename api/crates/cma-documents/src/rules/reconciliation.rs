use super::{checked_activation, DocumentError};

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeletionActivation<'a> {
    pub version: Option<i64>,
    pub kind: Option<&'a str>,
    pub phase: Option<&'a str>,
    pub inventory_sha256: Option<&'a str>,
    pub activation_id: Option<&'a str>,
    pub baseline_rows: Option<i64>,
    pub next_row: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeletionObligationFields<'a> {
    pub version: i64,
    pub kind: &'static str,
    pub owner_hash: &'a str,
    pub document_id: &'a str,
    pub request_hash: &'a str,
    pub revision: u64,
    pub deleted_at: &'a str,
    pub activation_id: &'a str,
    pub inventory_sha256: &'a str,
}

/// Rule — Write an obligation only for a ready activation and copy the exact deletion receipt and activation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_obligation_fields_result(prior, activation, result)))]
pub fn deletion_obligation_fields<'a>(
    prior: TombstoneSnapshot<'a>,
    activation: DeletionActivation<'a>,
) -> Result<DeletionObligationFields<'a>, DocumentError> {
    let (Some(activation_id), Some(inventory_sha256)) =
        (activation.activation_id, activation.inventory_sha256)
    else {
        return Err(DocumentError::Unavailable);
    };
    if !checked_activation(
        activation.version,
        activation.kind,
        activation.phase,
        Some(inventory_sha256),
        Some(activation_id),
        activation.baseline_rows,
        activation.next_row,
    ) {
        return Err(DocumentError::Unavailable);
    }
    Ok(DeletionObligationFields {
        version: 1,
        kind: "deletion",
        owner_hash: prior.owner_hash,
        document_id: prior.id,
        request_hash: prior.request_hash,
        revision: prior.deleted_revision,
        deleted_at: prior.deleted_at,
        activation_id,
        inventory_sha256,
    })
}

/// Rule — After admission, only a missing owner record triggers tombstone readback. Return every other error unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_owner_lookup_result(found, result)))]
pub fn deletion_owner_lookup<T>(found: Result<T, DocumentError>) -> Result<Option<T>, DocumentError> {
    match found {
        Ok(record) => Ok(Some(record)),
        Err(DocumentError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Rule — On a missing owner record, replay the retained receipt or preserve absence as NotFound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_owner_readback_result(found, result)))]
pub fn deletion_owner_readback<T>(
    found: Result<Option<T>, DocumentError>,
) -> Result<T, DocumentError> {
    found?.ok_or(DocumentError::NotFound)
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
