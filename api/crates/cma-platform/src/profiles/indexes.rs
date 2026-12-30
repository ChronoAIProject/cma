//! Index definitions for profile and immutable revision collections.

use mongodb::{bson::doc, options::IndexOptions, IndexModel};

// formal: no decision — Build the fixed profile index shapes and names from the supplied prefix.
pub fn profile_indexes(prefix: &str) -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "owner": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_owner_updated"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "visibility": 1, "kind": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {
                "visibility": 1,
                "retired_at": 1,
                "latest_published_at": -1,
                "name": 1,
                "_id": 1,
            })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace_order"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "name": "text", "description": "text" })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace_text"))
                    .build(),
            )
            .build(),
    ]
}

// formal: no decision — Build the fixed unique immutable revision index and its name.
pub fn revision_indexes(prefix: &str) -> Vec<IndexModel> {
    vec![IndexModel::builder()
        .keys(doc! { "profile_id": 1, "revision": 1 })
        .options(
            IndexOptions::builder()
                .name(format!("{prefix}_profile_revision"))
                .unique(true)
                .build(),
        )
        .build()]
}
