use mongodb::{bson::doc, options::IndexOptions, Database, IndexModel};

use crate::Result;

use super::debts::{CREDENTIAL_REVOKE, HOME_STORAGE_RELEASE, OUTBOX_DEBTS, PENDING};

pub(super) const AGENT_LOG: &str = "agent_log";

pub fn outbox_debt_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! {"debt_key": 1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        IndexModel::builder()
            .keys(doc! {"status": 1, "shard_id": 1, "next_attempt_at_ms": 1})
            .build(),
        IndexModel::builder()
            .keys(doc! {"status": 1, "created_at_ms": 1})
            .build(),
    ]
}

pub fn agent_log_sequence_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"agent_id": 1, "turn_id": 1, "seq_no": 1})
        .options(
            IndexOptions::builder()
                .unique(true)
                .partial_filter_expression(doc! {
                    "turn_id": {"$exists": true},
                    "seq_no": {"$type": "number"},
                })
                .build(),
        )
        .build()
}

pub(super) async fn register(db: &Database) -> Result<()> {
    crate::collection(
        db,
        OUTBOX_DEBTS,
        doc! {
            "$and": [
                {"$jsonSchema": {
                    "required": ["_id", "debt_key", "sandbox_id", "owner_id", "kind", "status",
                                 "shard_id", "payload", "attempts", "next_attempt_at_ms", "created_at_ms"],
                    "properties": {
                        "_id": {"bsonType": "string"},
                        "debt_key": {"bsonType": "string"},
                        "sandbox_id": {"bsonType": "string"},
                        "owner_id": {"bsonType": "string"},
                        "kind": {"enum": [CREDENTIAL_REVOKE, "channel_unbind", HOME_STORAGE_RELEASE]},
                        "status": {"enum": ["guard_pending", PENDING, "settled", "dead_letter"]},
                        "shard_id": {"bsonType": ["int", "long"], "minimum": 0, "maximum": 1023},
                        "payload": {"bsonType": "object"},
                        "attempts": {"bsonType": ["int", "long"], "minimum": 0},
                        "next_attempt_at_ms": {"bsonType": ["int", "long"]},
                        "created_at_ms": {"bsonType": ["int", "long"]},
                    },
                }},
                {"$expr": {"$eq": ["$_id", "$debt_key"]}},
            ],
        },
        true,
    )
    .await
    .map_err(|_| "outbox debt collection unavailable")?;
    crate::indexes(db, OUTBOX_DEBTS, outbox_debt_indexes())
        .await
        .map_err(|_| "outbox debt indexes unavailable")?;
    crate::indexes(db, AGENT_LOG, vec![agent_log_sequence_index()])
        .await
        .map_err(|_| "agent log sequence index unavailable")
}
