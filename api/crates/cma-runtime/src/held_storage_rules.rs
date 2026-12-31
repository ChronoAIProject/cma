//! Decisions for SQLite files rooted in the held import directory.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("held_storage_rules_spec.rs");

use crate::enforcement::exact_bytes;
use crate::held_import_rules::ledger_access_shape;

// SQLite sqlite3.h defines the lock levels and sqlite3.c defines the POSIX byte ranges.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK_NONE: i32 = 0;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK_SHARED: i32 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK_RESERVED: i32 = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK_PENDING: i32 = 3;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOCK_EXCLUSIVE: i32 = 4;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PENDING_BYTE: i64 = 0x4000_0000;

// Unix stat.st_blocks uses 512-byte units on the supported Linux and Darwin targets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BLOCK_BYTES: u64 = 512;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures held_file_rule(mode, links, owner, effective, allowed)))]
pub fn held_file_allowed(mode: u32, links: u64, owner: u32, effective: u32) -> bool {
    ledger_access_shape(mode, links) && owner == effective
}

#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures allocated_reserve_rule(length, blocks, required, present)))]
pub fn allocated_reserve(length: u64, blocks: u64, required: u64) -> bool {
    length == required
        && match blocks.checked_mul(BLOCK_BYTES) {
            Some(bytes) => bytes >= required,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures file_offset_rule(signed, offset)))]
pub fn file_offset(signed: i64) -> Option<u64> {
    if signed < 0 {
        None
    } else {
        Some(signed as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures transfer_window_rule(length, offset, window)))]
pub fn transfer_window(length: i32, offset: i64) -> Option<(usize, u64)> {
    if length < 0 {
        return None;
    }
    Some((length as usize, file_offset(offset)?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadStep {
    Advance(usize),
    ZeroFill,
    Retry,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures read_step_rule(observed, interrupted, step)))]
pub fn held_read_step(observed: Result<usize, Option<i32>>, interrupted: i32) -> ReadStep {
    match observed {
        Ok(0) => ReadStep::ZeroFill,
        Ok(count) => ReadStep::Advance(count),
        Err(errno) if errno == Some(interrupted) => ReadStep::Retry,
        Err(_) => ReadStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures signed_file_size_rule(length, size)))]
pub fn signed_file_size(length: Option<u64>) -> Option<i64> {
    let length = length?;
    Some(length as i64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileControl {
    LockState,
    HasMoved,
    Unsupported,
}

// SQLite sqlite3.h assigns LOCKSTATE=1 and HAS_MOVED=20.
#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures file_control_rule(operation, command)))]
pub fn held_file_control(operation: i32) -> FileControl {
    match operation {
        1 => FileControl::LockState,
        20 => FileControl::HasMoved,
        _ => FileControl::Unsupported,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures sync_directory_rule(name@, needed)))]
pub fn sync_directory_after_file(name: &[u8]) -> bool {
    exact_bytes(name, b"ledger.sqlite3-journal")
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_file_rule(original, current, same)))]
pub fn same_held_file(original: (u64, u64), current: (u64, u64)) -> bool {
    original.0 == current.0 && original.1 == current.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures reserved_in_memory_rule(level, held)))]
pub fn reserved_in_memory(level: i32) -> bool {
    level >= LOCK_RESERVED
}

#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures observed_reserved_rule(status, kind, unlocked, held)))]
pub fn observed_reserved_lock(status: i32, kind: i16, unlocked: i16) -> Option<i32> {
    if status != 0 {
        None
    } else if kind == unlocked {
        Some(0)
    } else {
        Some(1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeMode {
    Read,
    Write,
    Unlock,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub mode: RangeMode,
    pub start: i64,
    pub length: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockPlan {
    Keep,
    Shared(ByteRange, ByteRange, ByteRange),
    Reserved(ByteRange),
    Exclusive(ByteRange, ByteRange),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures lock_plan_rule(current, requested, plan)))]
pub fn lock_plan(current: i32, requested: i32) -> LockPlan {
    if requested <= current {
        return LockPlan::Keep;
    }
    match requested {
        LOCK_SHARED => LockPlan::Shared(
            ByteRange {
                mode: RangeMode::Read,
                start: PENDING_BYTE,
                length: 1,
            },
            ByteRange {
                mode: RangeMode::Read,
                start: PENDING_BYTE + 2,
                length: 510,
            },
            ByteRange {
                mode: RangeMode::Unlock,
                start: PENDING_BYTE,
                length: 1,
            },
        ),
        LOCK_RESERVED => LockPlan::Reserved(ByteRange {
            mode: RangeMode::Write,
            start: PENDING_BYTE + 1,
            length: 1,
        }),
        LOCK_EXCLUSIVE => LockPlan::Exclusive(
            ByteRange {
                mode: RangeMode::Write,
                start: PENDING_BYTE,
                length: 1,
            },
            ByteRange {
                mode: RangeMode::Write,
                start: PENDING_BYTE + 2,
                length: 510,
            },
        ),
        _ => LockPlan::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockPlan {
    All(ByteRange),
    Downgrade(ByteRange, ByteRange),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures unlock_plan_rule(requested, plan)))]
pub fn unlock_plan(requested: i32) -> UnlockPlan {
    match requested {
        LOCK_NONE => UnlockPlan::All(ByteRange {
            mode: RangeMode::Unlock,
            start: PENDING_BYTE,
            length: 512,
        }),
        LOCK_SHARED => UnlockPlan::Downgrade(
            ByteRange {
                mode: RangeMode::Read,
                start: PENDING_BYTE + 2,
                length: 510,
            },
            ByteRange {
                mode: RangeMode::Unlock,
                start: PENDING_BYTE,
                length: 2,
            },
        ),
        _ => UnlockPlan::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sqlite_status_precedence_rule(operation, cleanup, result)))]
pub fn sqlite_status_precedence(operation: i32, cleanup: i32) -> i32 {
    if cleanup == 0 {
        operation
    } else {
        cleanup
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(level => ensures retained_lock_level_rule(status, prior, requested, level)))]
pub fn retained_lock_level(status: i32, prior: i32, requested: i32) -> i32 {
    if status == 0 {
        requested
    } else {
        prior
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeResult {
    Set,
    Busy,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_result_rule(status, errno, again, access, result)))]
pub fn range_result(status: i32, errno: Option<i32>, again: i32, access: i32) -> RangeResult {
    if status == 0 {
        RangeResult::Set
    } else if errno == Some(again) || errno == Some(access) {
        RangeResult::Busy
    } else {
        RangeResult::Failed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveStep {
    Truncate(u64),
    Sync,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures reserve_release_rule(plan)))]
pub fn reserve_release_plan() -> (&'static [u8], [ReserveStep; 2]) {
    (
        b"emergency.reserve\0",
        [ReserveStep::Truncate(0), ReserveStep::Sync],
    )
}
