//! Read back every migration recorded in the Agent Manager lifecycle ledger.
//! Wave 1 convergence predates every current command, so status is its only
//! route; nothing here can plan, apply or reconcile it again.
use cma_service_migrations::{atomic_lifecycle, Runner};
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, ReadPreference},
    Collection, Database,
};
use serde_json::{json, Value};

use super::{outbox_owner_index, startup_schema, warm_pool_v2, Result, IO};

/// The shipped Wave 1 identity. The registry keeps its manifest private, so
/// the runner lookup refuses this name if it is ever unregistered.
pub(super) const WAVE_ONE_ID: &str = "atomic-lifecycle-v2-convergence";

/// Every manifest the lifecycle runner registers, in registry order.
const REGISTERED: [&str; 6] = [
    WAVE_ONE_ID,
    atomic_lifecycle::MIGRATION_ID,
    outbox_owner_index::ID,
    atomic_lifecycle::REVIVE_DRAIN_BOOTSTRAP_ID,
    warm_pool_v2::ID,
    startup_schema::ID,
];

/// The runner's status for one migration, plus each registered migration's
/// checksum and exact completion receipt from the authoritative ledger.
pub(super) async fn status(runner: &Runner, database: &Database, id: &str) -> Result<Value> {
    let mut status = runner.status(runner.manifest(id)?).await?;
    let rows = database.collection::<Document>(atomic_lifecycle::LEDGER);
    let unlisted = doc! {"kind": "completion", "migration": {"$nin": REGISTERED.to_vec()}};
    if read(&rows, unlisted).await?.is_some() {
        return Err("lifecycle ledger history omits a completed migration");
    }
    let mut history = Vec::with_capacity(REGISTERED.len());
    for migration in REGISTERED {
        let manifest = runner.manifest(migration)?;
        let completion = read(&rows, doc! {"_id": format!("completed:{migration}")}).await?;
        // The runner also proves the linked attempt completed, as status does.
        let completed = completion.is_some() && runner.completed(manifest).await?;
        history.push(json!({
            "migration": migration,
            "checksum": manifest.checksum(),
            "prerequisites": manifest.prerequisites,
            "completed": completed,
            "completion": completion,
        }));
    }
    status["history"] = Value::Array(history);
    Ok(status)
}

async fn read(rows: &Collection<Document>, filter: Document) -> Result<Option<Document>> {
    rows.find_one(filter)
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .max_time(IO)
        .await
        .map_err(|_| "migration ledger history unavailable")
}
