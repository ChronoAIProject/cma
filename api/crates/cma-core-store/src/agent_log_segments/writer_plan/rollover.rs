//! Admission and rollover decisions for an encoded publication.

use super::capacity::{segment_fits, AppendCapacity, NORMAL};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rollover_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_APPEND_BATCH: usize = 64;

/// Permission is resolved from durable gate and admission evidence before planning.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RolloverPermission {
    Closed,
    Normal,
    LegacyRecovery,
    SegmentedRecovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceFormat {
    Legacy,
    Segmented,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RolloverAction {
    Append,
    Seal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RolloverRefusal {
    Corrupt,
    Capacity,
    AdmissionClosed,
}

// Rule — Admit batches of up to 64 entries, including empty batches.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures append_batch_size_valid(pending, allowed)))]
pub fn append_batch_size_allowed(pending: usize) -> bool {
    pending <= MAX_APPEND_BATCH
}

// Rule — Refuse a batch that cannot fit in an empty normal segment. Otherwise only a nonempty batch can require a rollover.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures normal_rollover_rule(active, pending, result)))]
pub fn normal_required(active: (i64, i64), pending: (i64, i64)) -> Option<bool> {
    if !segment_fits(AppendCapacity::Normal, (0, 0), pending) {
        return None;
    }
    Some(pending.0 != 0 && !segment_fits(AppendCapacity::Normal, active, pending))
}

// Rule — Seal only for a full legacy segment, a valid recovery, or a nonempty overflowing append, and honor the original admission and refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollover_action_rule(source, permission, ordinal, class, active, pending, result)))]
pub fn action(
    source: SourceFormat,
    permission: RolloverPermission,
    ordinal: i64,
    class: AppendCapacity,
    active: (i64, i64),
    pending: (i64, i64),
) -> Result<RolloverAction, RolloverRefusal> {
    let legacy = matches!(source, SourceFormat::Legacy);
    let closed = matches!(permission, RolloverPermission::Closed);
    if (legacy && ordinal != 0)
        || (matches!(permission, RolloverPermission::LegacyRecovery) && !legacy)
        || (matches!(permission, RolloverPermission::SegmentedRecovery) && legacy)
    {
        return Err(RolloverRefusal::Corrupt);
    }
    if legacy && closed {
        return Err(RolloverRefusal::AdmissionClosed);
    }
    if !segment_fits(class, (0, 0), pending) {
        return Err(RolloverRefusal::Capacity);
    }
    let recovery = matches!(
        permission,
        RolloverPermission::LegacyRecovery | RolloverPermission::SegmentedRecovery
    );
    let normal = matches!(class, AppendCapacity::Normal);
    if recovery && (pending.0 != 0 || !normal) {
        return Err(RolloverRefusal::Corrupt);
    }
    let full_legacy = legacy && (active.0 >= NORMAL.0 as i64 || active.1 >= NORMAL.1 as i64);
    let exceeds_segment = pending.0 != 0 && !segment_fits(class, active, pending);
    if !(full_legacy || recovery || exceeds_segment) {
        return Ok(RolloverAction::Append);
    }
    if active.0 == 0 || (!legacy && !normal) {
        return Err(RolloverRefusal::Capacity);
    }
    if closed {
        return Err(RolloverRefusal::AdmissionClosed);
    }
    Ok(RolloverAction::Seal)
}
