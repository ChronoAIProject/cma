//! Bind closed ledger inspection and copies to their original observations.

use crate::filesystem_rules::descriptor_identity_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_inspection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DatabaseStamp {
    pub length: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

// Rule — Require the exact original file length and both timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures same == database_stamp_rule(observed, original),
))]
pub fn database_stamp_matches(observed: &DatabaseStamp, original: &DatabaseStamp) -> bool {
    observed.length == original.length
        && observed.modified.0 == original.modified.0
        && observed.modified.1 == original.modified.1
        && observed.changed.0 == original.changed.0
        && observed.changed.1 == original.changed.1
}

// Rule — An accepted copy must consume exactly the original stamped length.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures complete == closed_copy_length_rule(copied, stamp),
))]
pub fn closed_copy_complete(copied: u64, stamp: &DatabaseStamp) -> bool {
    copied == stamp.length
}

// Rule — A destination reserve is released only when the retained source has no space left.
#[cfg_attr(verus_keep_ghost, verus_spec(release =>
    ensures release == copy_reserve_rule(remaining),
))]
pub fn copy_releases_reserve(remaining: u64) -> bool {
    remaining == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InspectionMode {
    Fresh,
    Retained(u32),
}

// Rule — Use the fresh cap and reserve requirement, or the supplied retained page count.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures closed_inspection_limits_rule(mode, plan),
))]
pub fn closed_inspection_limits(mode: InspectionMode) -> (u64, bool) {
    match mode {
        InspectionMode::Fresh => (128 * 4096, true),
        InspectionMode::Retained(pages) => (u64::from(pages) * 4096, false),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InspectionMetadataHold {
    Directory,
    File,
    LinkCount,
    Mode,
    Owner,
}

// Rule — Admit a private owned directory or singly linked file at its assigned slot.
#[cfg_attr(verus_keep_ghost, verus_spec(refused =>
    ensures closed_inspection_metadata_rule(slot, directory, file, links, mode, uid, owner, refused),
))]
pub fn closed_inspection_metadata(
    slot: usize,
    directory: bool,
    file: bool,
    links: u64,
    mode: u32,
    uid: u32,
    owner: u32,
) -> Option<InspectionMetadataHold> {
    if slot == 0 && !directory {
        Some(InspectionMetadataHold::Directory)
    } else if slot != 0 && !file {
        Some(InspectionMetadataHold::File)
    } else if slot != 0 && links != 1 {
        Some(InspectionMetadataHold::LinkCount)
    } else if mode & 0o077 != 0 {
        Some(InspectionMetadataHold::Mode)
    } else if uid != owner {
        Some(InspectionMetadataHold::Owner)
    } else {
        None
    }
}

// Rule — The held database must match its original inode and fit the selected byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == closed_database_identity_rule(original, observed, stamp, maximum),
))]
pub fn closed_database_fits(
    original: [(u64, u64); 3],
    observed: (u64, u64),
    stamp: &DatabaseStamp,
    maximum: u64,
) -> bool {
    descriptor_identity_matches(original[1].0, original[1].1, observed.0, observed.1)
        && stamp.length <= maximum
}
