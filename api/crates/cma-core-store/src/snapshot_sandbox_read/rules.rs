#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_batch_rule(snapshot, batched, result)))]
pub fn snapshot_uses_batch(snapshot: bool, batched: bool) -> bool {
    snapshot && batched
}
