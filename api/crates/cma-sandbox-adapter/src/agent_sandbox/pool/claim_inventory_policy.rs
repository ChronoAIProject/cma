//! Admit only an exact continuation of a native inventory snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_inventory_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REQUEST_BYTES: usize = 128 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_IDENTITIES: usize = 10_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_TOKEN_BYTES: usize = 16_384;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGES: usize = 100;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures claim_inventory_list_allowed_rule(zero_list, allowed)))]
pub fn claim_inventory_list_allowed(zero_list: bool) -> bool {
    !zero_list
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_inventory_label_rule(observed, deployment, result)))]
pub fn claim_inventory_label(observed: Option<&str>, deployment: &str) -> bool {
    matches!(observed, Some(observed) if observed == deployment)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_inventory_annotation_rule(bytes, result)))]
pub fn claim_inventory_annotation(bytes: usize) -> bool {
    bytes <= MAX_REQUEST_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InventoryPageError {
    MissingVersion,
    VersionChanged,
    MissingIdentity,
    RepeatedIdentity,
    IdentityLimit,
    ContinuationDidNotAdvance,
    PageLimit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_snapshot_version_rule(previous, observed, result)))]
pub fn inventory_snapshot_version<'a>(
    previous: Option<&str>,
    observed: Option<&'a str>,
) -> Result<&'a str, InventoryPageError> {
    let Some(observed) = observed else {
        return Err(InventoryPageError::MissingVersion);
    };
    if observed.is_empty() {
        return Err(InventoryPageError::MissingVersion);
    }
    if matches!(previous, Some(previous) if previous != observed) {
        return Err(InventoryPageError::VersionChanged);
    }
    Ok(observed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_identity_rule(observed, result)))]
pub fn inventory_identity(observed: Option<&str>) -> Result<&str, InventoryPageError> {
    match observed {
        Some(uid) if !uid.is_empty() => Ok(uid),
        _ => Err(InventoryPageError::MissingIdentity),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_registered_identity_rule(inserted, count, result)))]
pub fn inventory_registered_identity(
    inserted: bool,
    count: usize,
) -> Result<(), InventoryPageError> {
    if !inserted {
        Err(InventoryPageError::RepeatedIdentity)
    } else if count > MAX_IDENTITIES {
        Err(InventoryPageError::IdentityLimit)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_continuation_rule(cursor, result)))]
pub fn inventory_continuation(cursor: Option<&str>) -> Option<&str> {
    match cursor {
        Some(cursor) if !cursor.is_empty() => Some(cursor),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_token_length_rule(length, result)))]
pub fn inventory_token_length(length: usize) -> bool {
    length <= MAX_TOKEN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_next_page_rule(inserted, pages, result)))]
pub fn inventory_next_page(inserted: bool, pages: usize) -> Result<(), InventoryPageError> {
    if !inserted {
        Err(InventoryPageError::ContinuationDidNotAdvance)
    } else if pages >= MAX_PAGES {
        Err(InventoryPageError::PageLimit)
    } else {
        Ok(())
    }
}
