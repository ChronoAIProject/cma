//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let indexes = [
        // Historical-only DrainOriginal use has no synthetic Attach event.
        // This index resolves its exact reference for a later explicit reset.
        IndexModel::builder()
            .keys(doc! {"record.predecessor.binding_id":1})
            .build(),
        IndexModel::builder()
            .keys(doc! {"agent_id":1,"revision":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        IndexModel::builder()
            .keys(doc! {"binding_id":1})
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .partial_filter_expression(doc! {"binding_id":{"$type":"string"}})
                    .build(),
            )
            .build(),
    ];
    crate::store::schema::startup_indexes(collection, indexes)
        .await
        .map(|_| ())
        .map_err(|_| {
            layer2_core::StoreError::Unavailable("create channel usage history indexes".into())
        })
}
