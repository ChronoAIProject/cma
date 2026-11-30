//! Explicit Agent Manager migration for the atomic lifecycle cutover.
//! Importing the domain crate here would add a dependency from Event Gateway.

use mongodb::{bson::doc, Database};

use crate::{Manifest, Release, Result, Runner};

mod backfill;
mod convergence;
mod debts;
mod schema;
#[cfg(test)]
mod tests;

pub use debts::{debt_key, sandbox_shard_id, OUTBOX_DEBTS};
pub use schema::{agent_log_sequence_index, outbox_debt_indexes};

pub const MIGRATION_ID: &str = "atomic-lifecycle-v2-convergence";
pub const SERVICE: &str = "cma-agent-manager";

/// The preflight and application paths share the same schema and data filters.
pub async fn manifest(db: &Database) -> Result<Manifest> {
    Ok(Manifest {
        id: MIGRATION_ID,
        prerequisites: &[],
        definition: "register outbox and stream sequence indexes; converge legacy creation and revive; backfill CRC-32 shard buckets",
        schema_fingerprint: crate::describe(async {
            schema::register(db).await?;
            crate::schema::record(doc! {
                "convergence_version": 1,
                "debt_key": debts::KEY_NAMESPACE,
                "shard_algorithm": "crc32-ieee-utf8",
                "shard_bucket_count": i32::from(debts::SHARD_BUCKET_COUNT),
            })
            .map_err(crate::database_error)?;
            convergence::inspect(db).await?;
            backfill::inspect(db).await
        })
        .await?,
    })
}

/// Apply once under the Agent Manager's explicit migration ledger. Run at
/// cutover after the legacy lifecycle writers and in-flight effects drain.
pub async fn apply(
    runner: &Runner,
    checksum: &str,
    release: Release<'_>,
) -> Result<serde_json::Value> {
    if runner.service != SERVICE {
        return Err("atomic lifecycle migration requires the Agent Manager ledger");
    }
    let db = &runner.db;
    let manifest = manifest(db).await?;
    runner
        .apply(
            manifest,
            checksum,
            release,
            || async {
                if runner.completed(manifest).await? {
                    return crate::inspect(schema::register(db)).await;
                }
                crate::inspect(async {
                    schema::register(db).await?;
                    convergence::inspect(db).await?;
                    backfill::inspect(db).await
                })
                .await
            },
            || async {
                schema::register(db).await?;
                convergence::apply(db).await?;
                backfill::apply(db).await
            },
        )
        .await
}
