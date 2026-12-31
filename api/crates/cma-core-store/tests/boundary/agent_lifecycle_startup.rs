use cma_core_store::agent_lifecycle_startup::{owner_index, scan_indexes};
use mongodb::bson::{doc, serialize_to_document, Document};

/// The index as it is sent to the server.
fn sent(index: mongodb::IndexModel) -> (Document, Document) {
    let options = index.options.map(|options| serialize_to_document(&options));
    (index.keys, options.transpose().unwrap().unwrap_or_default())
}

#[test]
fn the_operation_indexes_keep_their_keys_names_and_order() {
    assert_eq!(
        sent(owner_index()),
        (
            doc! {"owner": 1, "key": 1},
            doc! {"name": "agent_lifecycle_owner_key", "unique": true}
        )
    );
    assert_eq!(
        scan_indexes().map(sent),
        [
            (
                doc! {"status": 1, "lease_expires_at": 1, "created_at": 1},
                doc! {}
            ),
            (doc! {"status": 1, "retry_at": 1, "created_at": 1}, doc! {}),
            (
                doc! {"status": 1, "creation_fence.epoch": 1, "_id": 1},
                doc! {"name": "creation_terminal_recovery"}
            ),
        ]
    );
}
