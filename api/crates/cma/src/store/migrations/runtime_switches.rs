use mongodb::Database;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    ledger::{Identity, Ledger},
    Result,
};
use crate::store::runtime_switches::schema;

pub(super) const ID: &str = "am-platform-runtime-switches-v1";
pub(super) const MAX_STEPS: i64 = 4;

pub(super) fn checksum() -> String {
    let mut digest = Sha256::new();
    digest.update(ID);
    digest.update(include_bytes!("../runtime_switches/schema.rs"));
    digest.update(cma_runtime_policy::RegistryV1::defaults_hash());
    format!("{:x}", digest.finalize())
}

pub(super) async fn inspect(database: &Database) -> Result<Value> {
    Ok(json!({
        "migration": ID, "checksum": checksum(), "phase": "expand",
        "pending_steps": schema::pending(database).await?,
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
    schema::pending(database).await?;
    ledger.initialize().await?;
    if ledger.completed().await? {
        if schema::pending(database).await? != 0 {
            return Err("runtime switch schema drift");
        }
        return Ok(json!({"migration":ID,"outcome":"already_completed"}));
    }
    let lease = ledger.claim(identity).await?;
    let outcome = async {
        let mut applied = 0;
        for _ in 0..MAX_STEPS {
            ledger.renew(&lease).await?;
            if !schema::apply_next(database).await? {
                break;
            }
            applied += 1;
        }
        if schema::pending(database).await? != 0 {
            return Err("runtime switch schema incomplete");
        }
        Ok(applied)
    }
    .await;
    ledger.finish(&lease, outcome).await?;
    Ok(json!({"migration":ID,"outcome":"completed","applied_schema_steps":outcome?}))
}
