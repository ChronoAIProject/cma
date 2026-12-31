//! Capacity and comparison limits for archive snapshots and retained installations.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_limits_spec.rs");

/// Charge one full receipt page before scanning any sibling, saturating at the counter maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_charge_rule(incoming, result)))]
pub fn retention_charge(incoming: u64) -> u64 {
    if incoming > u64::MAX - 4096 { u64::MAX } else { incoming + 4096 }
}

/// Count this sibling and reserve one of 32 tree slots for the incoming installation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_slot_rule(others, result)))]
pub fn retention_slot(others: usize) -> Option<usize> {
    if others < 31 { Some(others + 1) } else { None }
}

/// The final byte budget includes all retained content and one incoming marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_capacity_rule(total, result)))]
pub fn retention_capacity(total: u64) -> bool {
    total <= 512 * 1024 * 1024
}

/// Allow at most 16384 observations per tree including its root and depth 128 inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_node_rule(seen, depth, result)))]
pub fn retention_node(seen: usize, depth: usize) -> Option<usize> {
    if seen >= 16384 || depth > 128 { None } else { Some(seen + 1) }
}

/// Directory traversal takes precedence, otherwise accept only regular nonlink metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_entry_rule(directory, regular, symlink, result)))]
pub fn retention_entry(directory: bool, regular: bool, symlink: bool) -> Option<bool> {
    if directory { Some(true) } else if regular && !symlink { Some(false) } else { None }
}

/// Charge each regular file without wrapping the accumulated retained bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_sum_rule(prior, length, result)))]
pub fn retention_sum(prior: u64, length: u64) -> Option<u64> {
    if prior > 536870912 || length > 536870912 - prior { None } else { Some(prior + length) }
}

/// Copy only an ordinary archive file with one link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_source_rule(regular, links, result)))]
pub fn archive_source(regular: bool, links: u64) -> bool {
    regular && links == 1
}

/// Copy only the nine owner, group and other permission bits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_mode_rule(mode, result)))]
pub fn archive_mode(mode: u32) -> u32 {
    mode & 0o777
}

/// A root receipt is skipped by the caller, every other snapshot entry consumes one of 8192 slots.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_entry_rule(seen, result)))]
pub fn snapshot_entry(seen: usize) -> Option<usize> {
    if seen < 8192 { Some(seen + 1) } else { None }
}

/// Classify the stat mode before opening a directory or a plain file and refuse every other kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_kind_rule(mode, mask, directory, regular, result)))]
pub fn snapshot_kind(mode: u32, mask: u32, directory: u32, regular: u32) -> Option<bool> {
    let kind = mode & mask;
    if kind == directory { Some(true) } else if kind == regular { Some(false) } else { None }
}

/// Before hashing, the checked total includes this file and cannot exceed 256 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_bytes_rule(consumed, file, result)))]
pub fn snapshot_bytes(consumed: u64, file: u64) -> Option<u64> {
    if consumed > 268435456 || file > 268435456 - consumed { None } else { Some(consumed + file) }
}

/// Each read requests the largest available prefix of the remaining file up to one buffer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_chunk_rule(remaining, result)))]
pub fn digest_chunk(remaining: u64) -> usize {
    if remaining > 65536 { 65536 } else { remaining as usize }
}

/// A read must consume at least one byte and cannot exceed the outstanding bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_progress_rule(remaining, count, result)))]
pub fn digest_progress(remaining: u64, count: usize) -> Option<u64> {
    if count == 0 || count as u64 > remaining { None } else { Some(remaining - count as u64) }
}

/// Only a cross-volume rename error enters the descriptor copy path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures copy_fallback_rule(code, cross_volume, result)))]
pub fn copy_fallback(code: Option<i32>, cross_volume: i32) -> bool {
    match code { Some(errno) => errno == cross_volume, None => false }
}

/// A hard link cannot supply an archive-owned content digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linked_content_rule(links, result)))]
pub fn linked_content(links: u64) -> bool {
    links == 1
}
