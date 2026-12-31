//! Preparation journal recovery and custody of interrupted skill upgrades.
use crate::enforcement::{bytes_at, exact_bytes, lower_hex};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_preparation_spec.rs");

/// A gap or interrupted write closes the contiguous attempt history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_readable_rule(gap, index, limit, result)))]
pub fn attempt_readable(gap: bool, index: u32, limit: u32) -> bool {
    !gap && index > 0 && index <= limit
}

/// Only an exact request digest consumes a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_complete_rule(record, request, result)))]
pub fn attempt_complete(record: &[u8], request: &[u8]) -> bool {
    exact_bytes(record, request)
}

/// Only a strict initial segment may be removed before the next attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupted_write_rule(record, request, result)))]
pub fn interrupted_write(record: &[u8], request: &[u8]) -> bool {
    record.len() < request.len() && bytes_at(request, record, 0)
}

/// The next extraction requires a free attempt within the durable budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_available_rule(count, limit, result)))]
pub fn attempt_available(count: u32, limit: u32) -> bool {
    count < limit
}

/// Every staging probe must have a representable exclusive endpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures search_fits_rule(first, probes, result)))]
pub fn search_fits(first: usize, probes: usize) -> bool {
    probes <= usize::MAX - first
}

/// Require the canonical allocation bytes for the recovered device and current inode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_matches_rule(record, canonical, result)))]
pub fn allocation_matches(record: &[u8], canonical: Option<&[u8]>) -> bool {
    match canonical {
        Some(bytes) => exact_bytes(record, bytes),
        None => false,
    }
}

/// Read only bounded regular predecessor records without following links.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proof_file_rule(regular, symlink, size, result)))]
pub fn proof_file(regular: bool, symlink: bool, size: u64) -> bool {
    regular && !symlink && size <= 4096
}

/// Bind the predecessor record to the full request text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proof_request_rule(stored, requested, result)))]
pub fn proof_request(stored: &str, requested: &str) -> bool {
    stored == requested
}

/// Require exactly 64 lowercase hexadecimal bytes for every recorded tree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proof_digest_rule(digest, result)))]
pub fn proof_digest(digest: &[u8]) -> bool {
    lower_hex(digest, 64)
}

/// Any modern directory identity or comparison tree excludes the predecessor journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_evidence_rule(candidate, previous, comparison, tree, result)))]
pub fn legacy_evidence(candidate: bool, previous: bool, comparison: bool, tree: bool) -> bool {
    !candidate && !previous && !comparison && !tree
}

/// An interrupted or missing attempt cannot establish predecessor custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recoverable_attempt_rule(count, interrupted, result)))]
pub fn recoverable_attempt(count: u32, interrupted: bool) -> bool {
    count != 0 && !interrupted
}

/// Either the installed candidate or the displaced original must match its receipt and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_tree_rule(installed, displaced, result)))]
pub fn published_tree(installed: bool, displaced: bool) -> bool {
    installed || displaced
}

/// A failed digest read never authorizes retirement, even for empty expected text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tree_evidence_rule(actual, expected, result)))]
pub fn tree_evidence(actual: Option<&str>, expected: &str) -> bool {
    match actual {
        Some(digest) => digest == expected,
        None => false,
    }
}

/// Recovery requires the base or canonical numbered name and the exact original tree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_binding_rule(name, prefix, numbered, saved, original, result)))]
pub fn isolation_binding(name: &str, prefix: &str, numbered: Option<&str>, saved: &str, original: &str) -> bool {
    saved == original && (name == prefix || match numbered {
        Some(candidate) => candidate == name,
        None => false,
    })
}

/// An absent isolated stage requires both durable isolation and reclaim intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_retired_rule(isolated, reclaim, result)))]
pub fn isolation_retired(isolated: bool, reclaim: bool) -> bool {
    isolated && reclaim
}
