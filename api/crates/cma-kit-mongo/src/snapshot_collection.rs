//! Explicit read concern for snapshot sessions, preserving collection policy.

use mongodb::{
    bson::Document,
    options::{CollectionOptions, ReadConcern},
    Collection,
};

pub(super) mod rules;

use rules::{snapshot_collection_action, SnapshotCollectionAction};

// formal: core — Select snapshot read concern only when requested and preserve write concern and selection criteria. | driver boundary | Apply the selected action to the source and forward the original namespace, client and concerns. | snapshot_collection::rules::snapshot_collection_action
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
