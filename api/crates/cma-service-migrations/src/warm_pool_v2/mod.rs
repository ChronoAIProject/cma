//! Fourth successor Agent Manager migration for Warm Pool v2 contracts.
//!
//! Keeps `cma-service-migrations` isolated from `layer2-core` and `cma` so Event
//! Gateway never acquires an Agent Manager domain dependency.

use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use serde_json::Value;

use crate::atomic_lifecycle::{OUTBOX_DEBTS, SERVICE};
use crate::{Manifest, Release, Result, Runner};

mod legacy_cleanup;
mod schema;
#[cfg(test)]
mod tests;

pub use schema::{
    lane_releases_indexes, pool_claim_leases_indexes, warm_pool_targets_v2_indexes, LANE_RELEASES,
    LEGACY_WARM_SANDBOXES, POOL_CLAIM_CLEANUP, POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2,
};

pub const MIGRATION_ID: &str = "warm-pool-v2-targets-and-outbox";
pub const SHARD_BUCKET_COUNT: u16 = 1024;

/// IEEE CRC-32 with the reflected polynomial used by `crc32fast`, modulo 1024.
pub fn pool_shard_id(pool_id: &str) -> u16 {
    let mut crc = 0xffff_ffff_u32;
    for byte in pool_id.as_bytes() {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    (!crc % u32::from(SHARD_BUCKET_COUNT)) as u16
}

/// Extend `cma_am_lifecycle_migrator` with the minimal privileges required for
/// Warm Pool v2 schema creation, `outbox_debts` `collMod`, and legacy residue cleanup.
pub(crate) fn extend_role(mut role: Document, database: &str, apply: bool) -> Document {
    let grants = role
        .get_array_mut("privileges")
        .expect("migration role privileges");

    if apply {
        merge_collection_actions(grants, database, OUTBOX_DEBTS, &["collMod"]);
    }

    let additions = [
        (
            LANE_RELEASES,
            &["listIndexes"][..],
            &["createCollection", "createIndex"][..],
        ),
        (
            WARM_POOL_TARGETS_V2,
            &["listIndexes"][..],
            &["createCollection", "createIndex"][..],
        ),
        (
            POOL_CLAIM_LEASES,
            &["listIndexes"][..],
            &["createCollection", "createIndex"][..],
        ),
        (LEGACY_WARM_SANDBOXES, &["find"][..], &["update"][..]),
    ];

    for (collection, read, write) in additions {
        let mut actions = read.to_vec();
        if apply {
            actions.extend_from_slice(write);
        }
        merge_collection_actions(grants, database, collection, &actions);
    }

    role
}

fn merge_collection_actions(
    grants: &mut Vec<Bson>,
    database: &str,
    collection: &str,
    actions: &[&str],
) {
    let resource = doc! {"db": database, "collection": collection};
    if let Some(existing) = grants.iter_mut().find_map(|entry| {
        let entry = entry.as_document_mut()?;
        (entry.get_document("resource").ok() == Some(&resource)).then_some(entry)
    }) {
        let existing_actions = existing
            .get_array_mut("actions")
            .expect("migration role privilege actions");
        for action in actions {
            let value = Bson::String((*action).to_owned());
            if !existing_actions.contains(&value) {
                existing_actions.push(value);
            }
        }
        return;
    }

    grants.push(Bson::Document(doc! {
        "resource": resource,
        "actions": actions.iter().map(|action| (*action).to_owned()).collect::<Vec<_>>(),
    }));
}

pub async fn manifest(db: &Database) -> Result<Manifest> {
    Ok(Manifest {
        id: MIGRATION_ID,
        prerequisites: &[Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID],
        definition: "create warm pool v2 collections, validators and partial indexes; extend outbox_debts kind enum with pool_claim_cleanup; converge legacy warm_sandboxes residue",
        schema_fingerprint: crate::describe(async {
            schema::register(db).await?;
            crate::schema::record(doc! {
                "warm_pool_schema_version": 2,
                "shard_algorithm": "crc32-ieee-utf8",
                "shard_bucket_count": i32::from(SHARD_BUCKET_COUNT),
                "pool_claim_cleanup_kind": POOL_CLAIM_CLEANUP,
            })
            .map_err(crate::database_error)?;
            legacy_cleanup::inspect(db).await
        })
        .await?,
    })
}

pub async fn plan(runner: &Runner) -> Result<Value> {
    runner.plan_warm_pool_v2().await
}

pub async fn apply(runner: &Runner, checksum: &str, release: Release<'_>) -> Result<Value> {
    runner.apply_warm_pool_v2(checksum, release).await
}

impl Runner {
    pub const WARM_POOL_V2_MIGRATION_ID: &str = MIGRATION_ID;

    pub async fn plan_warm_pool_v2(&self) -> Result<Value> {
        let manifest = self.warm_pool_v2_manifest()?;
        self.plan(manifest, inspect(&self.db).await?).await
    }

    pub async fn apply_warm_pool_v2(&self, checksum: &str, release: Release<'_>) -> Result<Value> {
        let manifest = self.warm_pool_v2_manifest()?;
        self.apply(
            manifest,
            checksum,
            release,
            || inspect(&self.db),
            || async {
                schema::register(&self.db).await?;
                legacy_cleanup::apply(&self.db).await
            },
        )
        .await
    }

    fn warm_pool_v2_manifest(&self) -> Result<Manifest> {
        if self.service != SERVICE {
            return Err("warm pool v2 migration requires the Agent Manager ledger");
        }
        self.manifest(Self::WARM_POOL_V2_MIGRATION_ID)
    }
}

async fn inspect(db: &Database) -> Result<bool> {
    crate::inspect(async {
        schema::register(db).await?;
        legacy_cleanup::inspect(db).await
    })
    .await
}
