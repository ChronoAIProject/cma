//! Admission of current and retained source pages for a held ledger retirement.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_intake_spec.rs");

/// Only a strictly positive signed revision can identify a retained source observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_revision_rule(revision, result)))]
pub fn active_revision(revision: i64) -> bool {
    revision > 0
}

/// Validate the full singleton byte count before copying any untrusted strings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_width_rule(bytes, result)))]
pub fn inventory_width(bytes: i64) -> bool {
    bytes >= 0 && bytes <= 200000
}

/// An inventory comes from the exact sixteen-byte store and the configured generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_header_rule(store, generation, requested, result)))]
pub fn inventory_header(store: usize, generation: u64, requested: u64) -> bool {
    store == 16 && generation == requested
}

/// Require all five accounting values nonnegative and no more terminal rows than operations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_counts_rule(values, result)))]
pub fn inventory_counts(values: [i64; 5]) -> bool {
    values[0] >= 0 && values[1] >= 0 && values[2] >= 0 && values[3] >= 0
        && values[4] >= 0 && values[4] <= values[2]
}

/// A 4096-byte store has at least one page, a bounded free list and a sufficient page ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_geometry_rule(pages, result)))]
pub fn inventory_geometry(pages: [i64; 4]) -> bool {
    pages[0] == 4096 && pages[1] >= 1 && pages[2] >= 0 && pages[2] <= pages[1] && pages[3] >= pages[1]
}

/// Bound serialized identities, resource keys and configured path text by 65536 stored bytes each.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_key_width_rule(length, result)))]
pub fn inventory_key_width(length: usize) -> bool {
    length <= 65536
}

/// Look ahead once the page already holds 64 rows and resume at its final returned key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_full_rule(buffered, result)))]
pub fn inventory_full(buffered: usize) -> bool {
    buffered == 64
}

/// The signed SQLite length must fit one 2 MiB source page before materialization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_source_bytes_rule(length, result)))]
pub fn inventory_source_bytes(length: i64) -> bool {
    length >= 0 && length <= 2097152
}

/// Decode only zero or one as the normal and cleanup flags.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_flag_rule(value, result)))]
pub fn inventory_flag(value: i64) -> Option<bool> {
    match value { 0 => Some(false), 1 => Some(true), _ => None }
}

/// Reject an oversized row outright, defer a fitting row that would cross this page and otherwise charge the exact total.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_charge_rule(used, row, limit, result)))]
pub fn page_charge(used: usize, row: usize, limit: usize) -> Option<Option<usize>> {
    if row > limit {
        None
    } else if used > limit - row {
        Some(None)
    } else {
        Some(Some(used + row))
    }
}

/// A shared scope inherits the current generation; a retained generation can only move back.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_generation_rule(source, current, result)))]
pub fn inventory_generation(source: u64, current: u64) -> Option<u64> {
    if source > current { None } else if source == 0 { Some(current) } else { Some(source) }
}

/// The operation ID and all eight bytes of the generation key must match the decoded journal subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_source_identity_rule(id, observed, saved, computed, result)))]
pub fn indexed_source_identity(id: &str, observed: &str, saved: [u8; 8], computed: [u8; 8]) -> bool {
    id == observed && crate::enforcement::exact_bytes(&saved, &computed)
}

/// Generation binding is required exactly for a process in a home-bound inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures auxiliary_generation_rule(generation, process, home, result)))]
pub fn auxiliary_generation(generation: u64, process: bool, home: Option<&str>) -> bool {
    (generation != 0) == (process && home.is_some())
}

/// Reject negative reservation or process counters and any positive scope without a home binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_inventory_rule(pending, processes, generation, home, result)))]
pub fn scope_inventory(pending: i64, processes: i64, generation: u64, home: Option<&str>) -> bool {
    pending >= 0 && processes >= 0 && (generation == 0 || home.is_some())
}
