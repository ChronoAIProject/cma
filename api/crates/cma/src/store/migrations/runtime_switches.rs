use mongodb::Database;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    ledger::{Identity, Ledger},
    steps::Step,
    Result,
};
use crate::store::runtime_switches::{schema, schema_v2};

pub(super) const ID: &str = "am-platform-runtime-switches-v1";
pub(super) const MAX_STEPS: i64 = 4;
pub(super) const V2_ID: &str = "am-platform-runtime-switches-v2-expand";
pub(super) const V2_MAX_STEPS: i64 = 2;

pub(super) fn checksum() -> String {
    let mut digest = Sha256::new();
    digest.update(ID);
    digest.update(include_bytes!("../runtime_switches/schema.rs"));
    digest.update(cma_runtime_policy::RegistryV1::defaults_hash());
    format!("{:x}", digest.finalize())
}

pub(super) fn v2_checksum() -> String {
    let mut digest = Sha256::new();
    digest.update(V2_ID);
    digest.update(include_bytes!("../runtime_switches/schema_v2.rs"));
    digest.update(checksum());
    format!("{:x}", digest.finalize())
}

async fn pending(step: Step, database: &Database) -> Result<usize> {
    match step {
        Step::PlatformRuntimeSwitches => schema::pending(database).await,
        Step::PlatformRuntimeSwitchesV2 => schema_v2::pending(database).await,
        _ => Err("runtime switch migration step mismatch"),
    }
}

async fn apply_next(step: Step, database: &Database) -> Result<bool> {
    match step {
        Step::PlatformRuntimeSwitches => schema::apply_next(database).await,
        Step::PlatformRuntimeSwitchesV2 => schema_v2::apply_next(database).await,
        _ => Err("runtime switch migration step mismatch"),
    }
}

pub(super) async fn inspect(step: Step, database: &Database) -> Result<Value> {
    Ok(json!({
        "migration": step.id(), "checksum": step.checksum(), "phase": "expand",
        "pending_steps": pending(step, database).await?,
        "writes": false, "activation": false,
    }))
}

pub(super) async fn apply(
    ledger: &Ledger,
    database: &Database,
    identity: &Identity,
) -> Result<Value> {
    crate::store::sandbox_mongo::require_transaction_topology(database)
        .await
        .map_err(|_| "runtime switch migration requires transactions")?;
    let step = ledger.step;
    pending(step, database).await?;
    ledger.initialize().await?;
    if ledger.completed().await? {
        if pending(step, database).await? != 0 {
            return Err("runtime switch schema drift");
        }
        return Ok(json!({"migration":step.id(),"outcome":"already_completed"}));
    }
    let lease = ledger.claim(identity).await?;
    let outcome = async {
        let mut applied = 0;
        for _ in 0..step.max_changes() {
            ledger.renew(&lease).await?;
            if !apply_next(step, database).await? {
                break;
            }
            applied += 1;
        }
        if pending(step, database).await? != 0 {
            return Err("runtime switch schema incomplete");
        }
        Ok(applied)
    }
    .await;
    ledger.finish(&lease, outcome).await?;
    Ok(json!({"migration":step.id(),"outcome":"completed","applied_schema_steps":outcome?}))
}
