use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Database, IndexModel,
};

use crate::atomic_lifecycle::OUTBOX_DEBTS;
use crate::Result;

pub const LANE_RELEASES: &str = "lane_releases";
pub const WARM_POOL_TARGETS_V2: &str = "warm_pool_targets_v2";
pub const POOL_CLAIM_LEASES: &str = "pool_claim_leases";
pub const LEGACY_WARM_SANDBOXES: &str = "warm_sandboxes";
pub const POOL_CLAIM_CLEANUP: &str = "pool_claim_cleanup";

const CREDENTIAL_REVOKE: &str = "credential_revoke";
const CHANNEL_UNBIND: &str = "channel_unbind";
const HOME_STORAGE_RELEASE: &str = "home_storage_release";

pub fn lane_releases_indexes() -> Vec<IndexModel> {
    vec![IndexModel::builder()
        .keys(doc! {"shard_id": 1, "_id": 1})
        .build()]
}

pub fn warm_pool_targets_v2_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! {"shard_id": 1, "status": 1, "_id": 1})
            .options(
                IndexOptions::builder()
                    .name("warm_pool_targets_v2_non_retired_shard".to_owned())
                    .partial_filter_expression(doc! {
                        "status": {"$in": ["preparing", "active", "draining", "removing"]},
                    })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {"lane_machine": 1, "mode": 1, "release_seq": -1})
            .options(
                IndexOptions::builder()
                    .name("warm_pool_targets_v2_live_lane_mode".to_owned())
                    .partial_filter_expression(doc! {
                        "status": {"$in": ["preparing", "active"]},
                    })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {"status": 1, "active_claims": 1, "last_detached_at_ms": 1})
            .options(
                IndexOptions::builder()
                    .name("warm_pool_targets_v2_reclaim_eligibility".to_owned())
                    .partial_filter_expression(doc! {
                        "status": {"$in": ["active", "draining", "removing"]},
                    })
                    .build(),
            )
            .build(),
    ]
}

pub fn pool_claim_leases_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! {"pool_id": 1, "_id": 1})
            .build(),
        IndexModel::builder()
            .keys(doc! {"sandbox_id": 1, "_id": 1})
            .build(),
    ]
}

pub(super) fn lane_releases_validator() -> Document {
    doc! {
        "$jsonSchema": {
            "bsonType": "object",
            "required": ["_id", "status", "shard_id", "release_seq"],
            "properties": {
                "_id": {"enum": ["agent", "machine"]},
                "status": {"enum": ["active"]},
                "shard_id": {"bsonType": ["int", "long"], "minimum": 0, "maximum": 1023},
                "release_seq": {"bsonType": ["int", "long"], "minimum": 0},
                "active_image": {"bsonType": ["string", "null"]},
                "active_default_pool_id": {"bsonType": ["string", "null"]},
                "active_operator_replicas": {
                    "bsonType": ["int", "long", "null"],
                    "minimum": 0,
                    "maximum": 1000,
                },
                "candidate": {
                    "bsonType": ["object", "null"],
                    "required": [
                        "pool_id",
                        "target_image",
                        "release_seq",
                        "registered_at_ms",
                        "deadline_at_ms",
                    ],
                    "properties": {
                        "pool_id": {"bsonType": "string", "minLength": 1},
                        "target_image": {"bsonType": "string", "minLength": 1},
                        "release_seq": {"bsonType": ["int", "long"], "minimum": 1},
                        "target_replicas": {
                            "bsonType": ["int", "long", "null"],
                            "minimum": 0,
                            "maximum": 1000,
                        },
                        "registered_at_ms": {"bsonType": ["int", "long"]},
                        "deadline_at_ms": {"bsonType": ["int", "long"]},
                    },
                },
                "op_lease": {"bsonType": ["object", "null"]},
            },
        }
    }
}

pub(super) fn warm_pool_targets_v2_validator() -> Document {
    doc! {
        "$and": [
            {"$jsonSchema": {
                "bsonType": "object",
                "required": [
                    "_id",
                    "shard_id",
                    "lane_machine",
                    "mode",
                    "status",
                    "isolation_profile_sha256",
                    "active_claims",
                    "target_replicas",
                    "release_seq",
                ],
                "properties": {
                    "_id": {"bsonType": "string", "minLength": 1},
                    "shard_id": {"bsonType": ["int", "long"], "minimum": 0, "maximum": 1023},
                    "lane_machine": {"bsonType": "bool"},
                    "mode": {"enum": ["lane_default", "operator_custom", "on_demand_cold"]},
                    "status": {"enum": ["preparing", "active", "draining", "removing", "retired"]},
                    "isolation_profile_sha256": {"bsonType": "string", "minLength": 1},
                    "active_claims": {"bsonType": "long", "minimum": 0},
                    "target_replicas": {"bsonType": ["int", "long"], "minimum": 0, "maximum": 1000},
                    "operator_replicas": {
                        "bsonType": ["int", "long", "null"],
                        "minimum": 0,
                        "maximum": 1000,
                    },
                    "release_seq": {"bsonType": ["int", "long"], "minimum": 0},
                    "retire_eligible_after_ms": {"bsonType": ["int", "long", "null"]},
                    "last_detached_at_ms": {"bsonType": ["int", "long"]},
                    "idle_ttl_ms": {"bsonType": ["int", "long", "null"], "minimum": 0},
                    "op_lease": {"bsonType": ["object", "null"]},
                },
            }},
            // Invariant I2: no pool may enter removing or retired while claims remain in flight.
            {"$or": [
                {"status": {"$nin": ["removing", "retired"]}},
                {"active_claims": 0_i64},
            ]},
        ],
    }
}

pub(super) fn pool_claim_leases_validator() -> Document {
    doc! {
        "$jsonSchema": {
            "bsonType": "object",
            "required": [
                "_id",
                "pool_id",
                "sandbox_id",
                "owner_id",
                "claim_name",
                "op_id",
                "op_fence",
                "created_at_ms",
            ],
            "properties": {
                "_id": {"bsonType": "string", "minLength": 1},
                "pool_id": {"bsonType": "string", "minLength": 1},
                "sandbox_id": {"bsonType": "string", "minLength": 1},
                "owner_id": {"bsonType": "string", "minLength": 1},
                "claim_name": {"bsonType": "string", "minLength": 1},
                "op_id": {"bsonType": "string", "minLength": 1},
                "op_fence": {"bsonType": ["int", "long"], "minimum": 1},
                "created_at_ms": {"bsonType": ["int", "long"]},
            },
        }
    }
}

/// Exact predecessor validator installed by `atomic-lifecycle-v2-convergence-safety`.
fn outbox_debts_predecessor_validator() -> Document {
    outbox_debts_validator(&[CREDENTIAL_REVOKE, CHANNEL_UNBIND, HOME_STORAGE_RELEASE])
}

/// Successor validator preserving all existing outbox rules while adding `pool_claim_cleanup`.
fn outbox_debts_successor_validator() -> Document {
    outbox_debts_validator(&[
        CREDENTIAL_REVOKE,
        CHANNEL_UNBIND,
        HOME_STORAGE_RELEASE,
        POOL_CLAIM_CLEANUP,
    ])
}

fn outbox_debts_validator(kinds: &[&str]) -> Document {
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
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
                    "kind": {"enum": kinds},
                    "status": {"enum": ["guard_pending", "pending", "settled", "dead_letter"]},
                    "shard_id": {"bsonType": ["int", "long"], "minimum": 0, "maximum": 1023},
                    "payload": {"bsonType": "object"},
                    "attempts": {"bsonType": ["int", "long"], "minimum": 0},
                    "next_attempt_at_ms": {"bsonType": ["int", "long"]},
                    "created_at_ms": {"bsonType": ["int", "long"]},
                },
            }},
            {"$expr": {"$eq": ["$_id", "$debt_key"]}},
        ],
    }
}

pub(super) async fn register(db: &Database) -> Result<()> {
    crate::collection(db, LANE_RELEASES, lane_releases_validator(), true)
        .await
        .map_err(|_| "lane releases collection unavailable")?;
    crate::indexes(db, LANE_RELEASES, lane_releases_indexes())
        .await
        .map_err(|_| "lane releases indexes unavailable")?;

    crate::collection(
        db,
        WARM_POOL_TARGETS_V2,
        warm_pool_targets_v2_validator(),
        true,
    )
    .await
    .map_err(|_| "warm pool targets v2 collection unavailable")?;
    crate::indexes(db, WARM_POOL_TARGETS_V2, warm_pool_targets_v2_indexes())
        .await
        .map_err(|_| "warm pool targets v2 indexes unavailable")?;

    crate::collection(db, POOL_CLAIM_LEASES, pool_claim_leases_validator(), true)
        .await
        .map_err(|_| "pool claim leases collection unavailable")?;
    crate::indexes(db, POOL_CLAIM_LEASES, pool_claim_leases_indexes())
        .await
        .map_err(|_| "pool claim leases indexes unavailable")?;

    crate::collection_with_predecessors(
        db,
        OUTBOX_DEBTS,
        outbox_debts_successor_validator(),
        false,
        vec![outbox_debts_predecessor_validator()],
    )
    .await
    .map_err(|_| "outbox debt validator upgrade unavailable")
}
