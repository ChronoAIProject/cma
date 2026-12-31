//! Retention receipt coordinates and strictly ordered archived source rows.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_evidence_spec.rs");

/// A purge envelope may use its last byte at 4096.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_receipt_rule(length, result)))]
pub fn bounded_receipt(length: usize) -> bool {
    length <= 4096
}

/// Only the exact purge action and original source store can use a bounded authority record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_owner_rule(action, recorded, requested, result)))]
pub fn purge_owner(action: &str, recorded: &str, requested: &str) -> bool {
    action == "purge_agent_slot" && recorded == requested
}

/// Retained scope bytes must match every byte of the requested slot key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_subject_rule(recorded, current, result)))]
pub fn purge_subject(recorded: &str, current: &str) -> bool {
    recorded == current
}

/// Require the exact nonzero originating fence, no later than the observed fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_stamps_rule(recorded, request, observed, result)))]
pub fn purge_stamps(recorded: u64, request: u64, observed: u64) -> bool {
    recorded == request && recorded != 0 && recorded <= observed
}

/// Generation, terminal rank and active revision must each be positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_terminal_rule(generation, rank, revision, result)))]
pub fn purge_terminal(generation: u64, rank: u64, revision: u64) -> bool {
    generation != 0 && rank != 0 && revision != 0
}

/// Absence and a present empty boot identifier stay distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_boot_rule(saved, bound, result)))]
pub fn purge_boot(saved: Option<&str>, bound: Option<&str>) -> bool {
    match (saved,bound) { (None,None) => true, (Some(a),Some(b)) => a == b, _ => false }
}

/// A read-only comparison accepts one through 64 source rows with the context inside the same 2 MiB budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_sources_rule(rows, total, result)))]
pub fn bounded_sources(rows: usize, total: Option<usize>) -> bool {
    rows > 0 && rows <= 64 && match total { Some(size) => size <= 2097152, None => false }
}

/// Order by kind, unsigned scope bytes and then UTF-8 key bytes, with no duplicate source coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_order_rule(before, after, result)))]
pub fn source_order(before: (u8, &[u8], &[u8]), after: (u8, &[u8], &[u8])) -> bool {
    before.0 < after.0 || (before.0 == after.0 && (
        crate::retained_exclusions::archive_path_precedes(before.1, after.1)
        || (crate::enforcement::exact_bytes(before.1, after.1)
            && crate::retained_exclusions::archive_path_precedes(before.2, after.2))))
}

/// The decoded row or context must fit the two MiB logical payload bound before shape validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures raw_source_width_rule(bytes, result)))]
pub fn raw_source_width(bytes: usize) -> bool {
    bytes <= 2097152
}

/// Former numeric arrays retain the inclusive eight MiB decode budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_row_width_rule(bytes, result)))]
pub fn legacy_row_width(bytes: usize) -> bool {
    bytes <= 8388608
}

/// Reserve both exact key widths and 256 bytes of SQLite fields before admitting encoded evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_row_room_rule(payload, scope, key, ceiling, result)))]
pub fn archive_row_room(payload: usize, scope: usize, key: usize, ceiling: usize) -> bool {
    if ceiling < 256 || key > ceiling - 256 {
        return false;
    }
    let remaining = ceiling - 256 - key;
    scope <= remaining && payload <= remaining - scope
}

/// The 1 MiB journal permits at most 349526 complete groups of four encoded bytes before decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures compact_field_width_rule(length, result)))]
pub fn compact_field_width(length: usize) -> bool {
    length <= 1398104
}

/// Apply the same journal byte limit after compact decoding or legacy array materialization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_field_width_rule(length, result)))]
pub fn decoded_field_width(length: usize) -> bool {
    length <= 1048576
}

/// Both the absent authority and completed removal must exist at the effective resource generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures disappearance_pair_rule(generation, authority, operation, result)))]
pub fn disappearance_pair(generation: u64, authority: Option<u64>, operation: Option<u64>) -> bool {
    match (authority, operation) { (Some(a), Some(b)) => a == generation && b == generation, _ => false }
}
