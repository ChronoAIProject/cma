//! Decide idle reclamation and reserve release from observed worker state.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_storage_worker_spec.rs");

// Rule — The retained store becomes eligible after at least 256 changes since its last attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures worker_reclaim_rule(identity, changes, last, eligible),
))]
pub fn worker_reclaim_due<Identity>(
    identity: Option<Identity>,
    changes: u64,
    last: u64,
) -> Option<Identity> {
    if changes.saturating_sub(last) >= 256 {
        identity
    } else {
        None
    }
}

// Rule — The original storage-hold response requests the reserve release.
#[cfg_attr(verus_keep_ghost, verus_spec(release =>
    ensures worker_reserve_rule(code, release),
))]
pub fn worker_releases_reserve(code: Option<&[u8]>) -> bool {
    match code {
        Some(code) => exact_bytes(code, b"mutation_ledger_storage_hold"),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReserveTarget<Native, Anchored> {
    Native(Native),
    Anchored(Anchored),
}

// Rule — A held directory is the sole reserve target when the worker has one.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures reserve_target_rule(path, anchor, target),
))]
pub fn reserve_target<Native, Anchored>(
    path: Native,
    anchor: Option<Anchored>,
) -> ReserveTarget<Native, Anchored> {
    match anchor {
        Some(directory) => ReserveTarget::Anchored(directory),
        None => ReserveTarget::Native(path),
    }
}
