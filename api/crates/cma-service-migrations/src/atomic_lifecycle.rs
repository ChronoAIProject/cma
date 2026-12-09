//! Explicit Agent Manager migration for the atomic lifecycle cutover.
//! Importing the domain crate here would add a dependency from Event Gateway.

use mongodb::{
    bson::{doc, Document},
    Database,
};

use crate::{Manifest, Release, Result, Runner};

mod backfill;
mod capture_hold_release;
mod convergence;
mod debts;
mod revive_drain;
mod schema;
#[cfg(test)]
mod tests;

mod wave_one;
mod work_step;

pub use debts::{debt_key, sandbox_shard_id, OUTBOX_DEBTS};
pub use revive_drain::{require_revive_predecessor_evidence, revive_drain_index, ReviveDrainError};
pub use schema::{agent_log_sequence_index, outbox_debt_indexes};

pub const MIGRATION_ID: &str = "atomic-lifecycle-v2-convergence-safety";
pub const REVIVE_DRAIN_BOOTSTRAP_ID: &str = "atomic-lifecycle-revive-drain-index-v1";
pub const SERVICE: &str = "cma-agent-manager";
const MIGRATOR_ROLE: &str = "cma_am_lifecycle_migrator";
/// The older Agent Manager ledger uses a different receipt and lock format.
pub const LEDGER: &str = "agent_manager_lifecycle_migrations";

pub fn role(database: &str, apply: bool) -> Document {
    let mut privileges = vec![
        doc! {"resource": {"db": database, "collection": ""}, "actions": ["listCollections"]},
        doc! {"resource": {"db": database, "collection": LEDGER}, "actions":
        if apply { vec!["find", "insert", "update", "createCollection"] } else { vec!["find"] }},
    ];
    let collections = [
        (
            "sandboxes",
            &["find", "listIndexes"][..],
            &["update", "createIndex", "createCollection"][..],
        ),
        ("workspaces", &["find"][..], &["update"][..]),
        ("agents", &["find"][..], &["update"][..]),
        ("agent_commands", &["find"][..], &["update"][..]),
        ("sandbox_credentials", &["find"][..], &[][..]),
        ("sandbox_credential_issuance", &["find"][..], &[][..]),
        ("sandbox_credential_revocations", &["find"][..], &[][..]),
        ("agent_log", &["listIndexes"][..], &["createIndex"][..]),
        (
            OUTBOX_DEBTS,
            &["find", "listIndexes"][..],
            &["insert", "update", "createIndex", "createCollection"][..],
        ),
    ];
    privileges.extend(collections.map(|(collection, read, write)| {
        let mut actions = read.to_vec();
        if apply {
            actions.extend_from_slice(write);
        }
        doc! {"resource": {"db": database, "collection": collection}, "actions": actions}
    }));
    crate::warm_pool_v2::extend_role(
        doc! {"createRole": MIGRATOR_ROLE, "privileges": privileges, "roles": []},
        database,
        apply,
    )
}

pub async fn runner(db: &Database) -> Result<Runner> {
    runner_with(db, &[]).await
}

/// Keep the Agent Manager's migration history under the same lease and reader floor.
pub async fn runner_with(db: &Database, additional: &[Manifest]) -> Result<Runner> {
    let mut manifests = vec![
        wave_one::MANIFEST,
        manifest(db).await?,
        wave_one::owner_index::manifest(db).await?,
        revive_drain::bootstrap_manifest(db).await?,
        crate::warm_pool_v2::manifest(db).await?,
    ];
    manifests.extend_from_slice(additional);
    Ok(Runner::new(db, LEDGER, SERVICE, &manifests))
}

/// The preflight and application paths share the same schema and data filters.
pub async fn manifest(db: &Database) -> Result<Manifest> {
    Ok(Manifest {
        id: MIGRATION_ID,
        prerequisites: &[],
        definition: "register outbox and stream sequence indexes; converge legacy creation, credential rotation and revive; release predecessor checkpoint holds; backfill CRC-32 shard buckets",
        schema_fingerprint: crate::describe(async {
            schema::register(db).await?;
            crate::schema::record(doc! {
                "convergence_version": 2,
                "debt_key": debts::KEY_NAMESPACE,
                "shard_algorithm": "crc32-ieee-utf8",
                "shard_bucket_count": i32::from(debts::SHARD_BUCKET_COUNT),
            })
            .map_err(crate::database_error)?;
            convergence::inspect(db, false).await?;
            wave_one::inspect(db).await?;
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
    let manifest = registered_manifest(runner).await?;
    if checksum != manifest.checksum() {
        return Err("manifest checksum mismatch");
    }
    release.validate(runner.service)?;
    revive_drain::bootstrap(runner, &release).await?;
    revive_drain::enforce(&runner.db).await?;
    let db = &runner.db;
    if runner.completed(manifest).await? {
        // An earlier completed apply published converged rows with the settled
        // step. Remove it under a follow-up receipt; the completion stays intact.
        if !inspect(runner, manifest).await? {
            return Err("completed migration postcondition drift");
        }
        return runner
            .prepare_after_completion(
                manifest,
                checksum,
                release,
                || work_step::ready(db),
                || work_step::apply(db),
            )
            .await;
    }
    runner
        .apply(
            manifest,
            checksum,
            release,
            || ready(runner, manifest),
            || async {
                revive_drain::enforce(db).await?;
                schema::register(db).await?;
                if runner.completed(wave_one::MANIFEST).await? {
                    wave_one::apply(db).await?;
                }
                convergence::apply(db).await?;
                backfill::apply(db).await?;
                // As after completion, rewrite the work state only once the
                // cutover is otherwise ready. This also proves the Wave 1
                // repair, which selects its rows by the settled step.
                if inspect(runner, manifest).await? {
                    work_step::apply(db).await?;
                }
                Ok(())
            },
        )
        .await
}

pub async fn plan(runner: &Runner) -> Result<serde_json::Value> {
    let manifest = registered_manifest(runner).await?;
    if !revive_drain::index_ready(&runner.db).await? {
        let mut result = runner.plan(manifest, false).await?;
        result["revive_drain_preflight"] = serde_json::json!("index_bootstrap_required");
        return Ok(result);
    }
    revive_drain::enforce(&runner.db).await?;
    runner.plan(manifest, ready(runner, manifest).await?).await
}

async fn registered_manifest(runner: &Runner) -> Result<Manifest> {
    if runner.service != SERVICE {
        return Err("atomic lifecycle migration requires the Agent Manager ledger");
    }
    manifest(&runner.db).await
}

/// The manifest postcondition, followed by the reader-compatible work state.
async fn ready(runner: &Runner, manifest: Manifest) -> Result<bool> {
    Ok(inspect(runner, manifest).await? && work_step::ready(&runner.db).await?)
}

async fn inspect(runner: &Runner, manifest: Manifest) -> Result<bool> {
    let db = &runner.db;
    let completed = runner.completed(manifest).await?;
    crate::inspect(async {
        schema::register(db).await?;
        convergence::inspect(db, completed).await?;
        if !completed {
            if runner.completed(wave_one::MANIFEST).await? {
                wave_one::inspect(db).await?;
            }
            backfill::inspect(db).await?;
        }
        Ok(())
    })
    .await
}
