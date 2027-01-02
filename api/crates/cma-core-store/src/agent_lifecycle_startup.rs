//! Startup indexes of the retained Agent operations.
use mongodb::{bson::doc, options::IndexOptions, IndexModel};

/// The index of one operation for each key of an owner.
pub const OWNER_KEY_INDEX: &str = "agent_lifecycle_owner_key";

/// One operation for each key of an owner.
// formal: blocked — Construct the unique owner index. | MongoDB index model | The name and both keys are fixed. The replica fixture agent_lifecycle_startup::the_lifecycle_owner_key_is_unique_only_within_an_owner verifies both terms. | agent_lifecycle_startup::the_operation_indexes_keep_their_keys_names_and_order
pub fn owner_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "owner": 1, "key": 1 })
        .options(
            IndexOptions::builder()
                .name(OWNER_KEY_INDEX.to_owned())
                .unique(true)
                .build(),
        )
        .build()
}

/// The scans for expired leases, for due retries and for ended creations, in this order.
// formal: blocked — Construct the three scan indexes. | MongoDB index model | The keys, their order and the one name are fixed. | agent_lifecycle_startup::the_operation_indexes_keep_their_keys_names_and_order
pub fn scan_indexes() -> [IndexModel; 3] {
    [
        IndexModel::builder()
            .keys(doc! { "status": 1, "lease_expires_at": 1, "created_at": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "status": 1, "retry_at": 1, "created_at": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "status": 1, "creation_fence.epoch": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("creation_terminal_recovery".to_owned())
                    .build(),
            )
            .build(),
    ]
}
