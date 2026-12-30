//! Cursor custody and progress for the allocated source inventory.

use super::{completeness_rules::retained_text_matches, EvidenceError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_limit_rule(limit, result)))]
pub fn inventory_limit(limit: usize) -> bool {
    (1..=32).contains(&limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryIndex<'a> {
    pub version: Option<i64>,
    pub issuer: Option<&'a str>,
    pub registered: Option<i64>,
    pub unresolved: Option<i64>,
    pub complete: Option<bool>,
    pub after: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    inventory_resume_rule(index, issuer, result)
))]
pub fn inventory_resume<'a>(
    index: InventoryIndex<'a>,
    issuer: &str,
) -> Result<Option<(&'a str, i64)>, EvidenceError> {
    let count = index.registered.ok_or(EvidenceError::Corrupt)?;
    if index.version != Some(1)
        || !retained_text_matches(index.issuer, issuer)
        || count < 0
        || index.unresolved != Some(count)
    {
        return Err(EvidenceError::Corrupt);
    }
    match (index.complete, index.after) {
        (Some(true), _) => Ok(None),
        (Some(false), Some(after)) => Ok(Some((after, count))),
        _ => Err(EvidenceError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    inventory_advance_rule(registered, stream_retained, result)
))]
pub fn inventory_advance(registered: i64, stream_retained: bool) -> Result<i64, EvidenceError> {
    if !stream_retained {
        return Err(EvidenceError::Corrupt);
    }
    registered.checked_add(1).ok_or(EvidenceError::Corrupt)
}
