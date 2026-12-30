#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotCollectionAction {
    CloneSource,
    UseSnapshotReadConcern,
}

/// Rule — Clone the source when snapshot reads are off. When on, replace its read concern with snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_collection_action_rule(snapshot, result)))]
pub fn snapshot_collection_action(snapshot: bool) -> SnapshotCollectionAction {
    if snapshot {
        SnapshotCollectionAction::UseSnapshotReadConcern
    } else {
        SnapshotCollectionAction::CloneSource
    }
}
