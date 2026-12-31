use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Collection, IndexModel,
};

pub(in crate::store) fn agent_log_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "agent_id": 1, "seq": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_log_sequence".to_string())
                    .unique(true)
                    .build(),
            )
            .build(),
        cma_service_migrations::atomic_lifecycle::agent_log_sequence_index(),
    ]
}

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, agent_log_indexes())
        .await
        .map(|_| ())
        .map_err(|error| {
            layer2_core::StoreError::Unavailable(format!("agent log indexes: {error}"))
        })
}
