//! Explicit read concern for snapshot sessions, preserving collection policy.

use mongodb::{
    bson::Document,
    options::{CollectionOptions, ReadConcern},
    Collection,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("snapshot_collection_spec.rs");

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

// formal: core — Select snapshot read concern only when requested and preserve write concern and selection criteria. | driver boundary | Apply the selected action to the source and forward the original namespace, client and concerns. | snapshot_collection::snapshot_collection_action
pub fn snapshot_collection(source: &Collection<Document>, snapshot: bool) -> Collection<Document> {
    match snapshot_collection_action(snapshot) {
        SnapshotCollectionAction::CloneSource => source.clone(),
        SnapshotCollectionAction::UseSnapshotReadConcern => source
            .client()
            .database(&source.namespace().db)
            .collection_with_options(
                source.name(),
                CollectionOptions::builder()
                    .read_concern(ReadConcern::snapshot())
                    .write_concern(source.write_concern().cloned())
                    .selection_criteria(source.selection_criteria().cloned())
                    .build(),
            ),
    }
}
