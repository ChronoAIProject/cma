#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_policy_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveReadAdvance {
    Overflow,
    BeyondLength(u64),
    WithinLength(u64),
}

// Rule — Account for each read exactly and retain representable progress when the archive grows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_read_advance_rule(read, observed, length, result)))]
pub fn archive_read_advance(read: u64, observed: u64, length: u64) -> ArchiveReadAdvance {
    let Some(total) = read.checked_add(observed) else {
        return ArchiveReadAdvance::Overflow;
    };
    if total > length {
        ArchiveReadAdvance::BeyondLength(total)
    } else {
        ArchiveReadAdvance::WithinLength(total)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveReadStep {
    YieldChunk,
    VerifyEnd,
    RefuseEnd,
}

// Rule — Yield nonempty reads and recheck metadata only at EOF with the exact recorded count.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures archive_read_step_rule(chunk_bytes, read, expected, step)))]
pub fn archive_read_step(chunk_bytes: usize, read: u64, expected: u64) -> ArchiveReadStep {
    if chunk_bytes != 0 {
        ArchiveReadStep::YieldChunk
    } else if read == expected {
        ArchiveReadStep::VerifyEnd
    } else {
        ArchiveReadStep::RefuseEnd
    }
}

// Rule — A restored file must have exactly its original captured byte count.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures archive_restore_length_rule(observed, expected, matches)))]
pub fn archive_restore_length_matches(observed: u64, expected: u64) -> bool {
    observed == expected
}

// Rule — Match the entire actual digest with the original required spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures archive_restore_digest_rule(observed, expected, matches)))]
pub fn archive_restore_digest_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveBufferRead {
    Finished,
    Advance(usize),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_buffer_room_rule(position, capacity, result)))]
pub fn archive_buffer_has_room(position: usize, capacity: usize) -> bool {
    position < capacity
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_buffer_read_rule(position, observed, capacity, result)))]
pub fn archive_buffer_read(position: usize, observed: usize, capacity: usize) -> ArchiveBufferRead {
    if position > capacity || observed > capacity - position {
        ArchiveBufferRead::Refuse
    } else if observed == 0 {
        ArchiveBufferRead::Finished
    } else {
        ArchiveBufferRead::Advance(position + observed)
    }
}
