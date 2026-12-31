//! Admission and progress for the allocated Sandbox inventory.

use crate::usage_outbox_rules::same_outbox_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_inventory_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_page_limit_rule(requested, result)))]
pub fn inventory_page_limit(requested: usize) -> Option<usize> {
    if 1 <= requested && requested <= 32 {
        Some(requested)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryFields<'a> {
    pub version: Option<i64>,
    pub issuer: Option<&'a str>,
    pub registered: Option<i64>,
    pub unresolved: Option<i64>,
    pub complete: Option<bool>,
    pub after: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct InventoryPosition<'a> {
    pub after: &'a str,
    pub registered: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InventoryAdmission<'a> {
    Corrupt,
    Finished,
    Resume(InventoryPosition<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_admission_rule(fields, expected_issuer, result)))]
pub fn inventory_admission<'a>(
    fields: &InventoryFields<'a>,
    expected_issuer: &str,
) -> InventoryAdmission<'a> {
    let Some(registered) = fields.registered else {
        return InventoryAdmission::Corrupt;
    };
    if fields.version != Some(1)
        || !same_outbox_text(fields.issuer, Some(expected_issuer))
        || registered < 0
        || fields.unresolved != Some(registered)
    {
        return InventoryAdmission::Corrupt;
    }
    match (fields.complete, fields.after) {
        (Some(true), _) => InventoryAdmission::Finished,
        (Some(false), Some(after)) => {
            InventoryAdmission::Resume(InventoryPosition { after, registered })
        }
        _ => InventoryAdmission::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_advance_rule(registered, scanned, retained, result)))]
pub fn inventory_advance(
    registered: i64,
    scanned: &str,
    retained: bool,
) -> Option<InventoryPosition<'_>> {
    if !retained {
        return None;
    }
    Some(InventoryPosition {
        after: scanned,
        registered: registered.checked_add(1)?,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InventoryWriteKind {
    Insert,
    Replace,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryWrite<'a> {
    pub kind: InventoryWriteKind,
    pub after: &'a str,
    pub registered: i64,
    pub unresolved: i64,
    pub completed_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_write_rule(existing, position, completed_at, &result)))]
pub fn inventory_write<'a>(
    existing: bool,
    position: &InventoryPosition<'a>,
    completed_at: Option<&'a str>,
) -> InventoryWrite<'a> {
    InventoryWrite {
        kind: if existing {
            InventoryWriteKind::Replace
        } else {
            InventoryWriteKind::Insert
        },
        after: position.after,
        registered: position.registered,
        unresolved: position.registered,
        completed_at,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryCandidate<'a, T> {
    Checkpoint(T),
    Complete(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_candidate_rule(row, at, result)))]
pub fn inventory_candidate<T>(row: Option<T>, at: &str) -> InventoryCandidate<'_, T> {
    match row {
        Some(row) => InventoryCandidate::Checkpoint(row),
        None => InventoryCandidate::Complete(at),
    }
}
