use mongodb::bson::{doc, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let definitions = [
        (
            "agent_command_observations",
            doc! { "status": 1, "record.receipt.admitted_at": 1, "queue_deadline": 1 },
            false,
        ),
        (
            "agent_command_answer_admission",
            doc! { "agent_id": 1, "record.receipt.envelope.command.type": 1, "record.receipt.event_cursor": 1 },
            false,
        ),
        (
            "agent_command_work_scan",
            doc! { "status": 1, "_id": 1 },
            false,
        ),
        (
            "agent_command_idempotency",
            doc! { "scope": 1, "key_sha256": 1 },
            true,
        ),
        (
            "agent_command_order",
            doc! { "agent_id": 1, "agent_order": 1 },
            true,
        ),
        (
            "agent_command_queue",
            doc! { "agent_id": 1, "status": 1, "agent_order": 1 },
            false,
        ),
        (
            "agent_command_retained_authority",
            doc! { "record.receipt.envelope.agent_id": 1, "record.status": 1 },
            false,
        ),
    ];
    let mut indexes: Vec<_> = definitions
        .into_iter()
        .map(|(name, keys, unique)| {
            IndexModel::builder()
                .keys(keys)
                .options(
                    IndexOptions::builder()
                        .name(name.to_string())
                        .unique(unique)
                        .build(),
                )
                .build()
        })
        .collect();
    indexes.push(
        IndexModel::builder()
            .keys(doc! { "response_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_command_response".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "response_id": { "$type": "string" } })
                    .build(),
            )
            .build(),
    );
    indexes.push(
        IndexModel::builder()
            .keys(doc! { "external_event_key": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_command_external_event".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "external_event_key": { "$type": "string" } })
                    .build(),
            )
            .build(),
    );
    indexes.push(super::command_review::startup_index());
    crate::store::schema::startup_indexes(&collection, indexes)
        .await
        .map(|_| ())
        .map_err(|_| layer2_core::StoreError::Unavailable("create Agent command indexes".into()))
}
