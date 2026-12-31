//! Custody checks for the nonmutating ledger retirement preview.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
include!("ledger_retirement_preview_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SnapshotLineage<'a> {
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_snapshot_lineage_rule(snapshot, sandbox@, home, generation, allowed)))]
pub fn retirement_snapshot_lineage(
    snapshot: SnapshotLineage<'_>,
    sandbox: &[u8],
    home: Option<&[u8]>,
    generation: u64,
) -> bool {
    exact_bytes(snapshot.sandbox, sandbox)
        && match home {
            Some(home) => exact_bytes(snapshot.home, home),
            None => false,
        }
        && snapshot.generation == generation
}
