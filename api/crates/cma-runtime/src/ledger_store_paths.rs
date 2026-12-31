//! Decide directory preparation and physical reserve validity for retained ledger storage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_store_paths_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESERVE_BYTES: u64 = 16 * 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESERVE_BLOCK_BYTES: usize = 65_536;

// Rule — Fresh creation skips the not-yet-created directory and syncs the created entries.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures store_preparation_rule(create, plan),
))]
pub fn store_preparation(create: bool) -> (&'static str, usize, bool) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("create_store");
        reveal_strlit("open_existing_store");
    }
    if create {
        ("create_store", 1, true)
    } else {
        ("open_existing_store", 0, false)
    }
}

// Rule — An empty reserve stays spent. A full reserve requires sufficient allocated blocks.
#[cfg_attr(verus_keep_ghost, verus_spec(reserve =>
    ensures storage_reserve_rule(length, blocks, reserve),
))]
pub fn storage_reserve(length: u64, blocks: u64) -> Option<u64> {
    if length == 0 {
        return Some(0);
    }
    if length != RESERVE_BYTES {
        return None;
    }
    // stat(2) reports st_blocks in 512-byte units.
    match blocks.checked_mul(512) {
        Some(allocated) if allocated >= RESERVE_BYTES => Some(RESERVE_BYTES),
        _ => None,
    }
}

// Rule — Consuming fresh-store authority requires a full reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(full =>
    ensures full == storage_reserve_full_rule(remaining),
))]
pub fn storage_reserve_is_full(remaining: u64) -> bool {
    remaining == RESERVE_BYTES
}

// Rule — The production writer allocates the complete reserve in 64 KiB writes.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures storage_reserve_write_rule(plan),
))]
pub fn storage_reserve_writes() -> (u8, u64) {
    (0xa5, RESERVE_BYTES / RESERVE_BLOCK_BYTES as u64)
}
