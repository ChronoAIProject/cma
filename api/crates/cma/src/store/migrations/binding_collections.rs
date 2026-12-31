//! Bootstrap the namespaces required by the immutable binding index manifest.
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, ReadPreference, SelectionCriteria, WriteConcern},
    Database,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    ledger::{Identity, Ledger},
    Result,
};
use crate::store::{
    bindings::indexes_v1::COLLECTIONS,
    sandbox_mongo::{commit_transaction, CommitOutcome},
    schema::index_contract_v1::entries,
};

pub(super) const ID: &str = "am-binding-collections-v1";
const PARTIAL: &str = "binding collection bootstrap refused: partial binding schema";

pub(super) fn checksum() -> String {
    let mut digest = Sha256::new();
    digest.update(ID);
    digest.update(include_bytes!("binding_collections.rs"));
    for name in COLLECTIONS {
        digest.update([0]);
        digest.update(name.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

async fn missing(database: &Database) -> Result<i64> {
    let response = database
        .run_command(doc! {
            "listCollections": 1, "filter": {"name": {"$in": COLLECTIONS}},
            "cursor": {"batchSize": 6}, "maxTimeMS": 5000,
        })
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .await
        .map_err(|_| "binding collection inventory unavailable")?;
    let existing = entries(&response)?;
    if existing.is_empty() {
        return Ok(COLLECTIONS.len() as i64);
    }
    if existing.len() != COLLECTIONS.len() {
        return Err(PARTIAL);
    }
    if existing.iter().any(|row| {
        row.get_str("type").ok() != Some("collection")
            || !row.get_document("options").is_ok_and(Document::is_empty)
    }) {
        return Err("binding collection options differ from the reviewed bootstrap");
    }
    Ok(0)
}

pub(super) async fn plan(database: &Database) -> Result<Value> {
    Ok(
        json!({"migration": ID, "checksum": checksum(), "phase": "expand",
        "collections": COLLECTIONS, "missing_collections": missing(database).await?,
        "writes": false}),
    )
}

async fn create_all(database: &Database) -> Result<i64> {
    let count = missing(database).await?;
    if count == 0 {
        return Ok(0);
    }
    let mut session = database
        .client()
        .start_session()
        .await
        .map_err(|_| "binding bootstrap session unavailable")?;
    // MongoDB requires local read concern for explicit DDL inside a transaction.
    session
        .start_transaction()
        .read_concern(ReadConcern::local())
        .write_concern(WriteConcern::majority())
        .await
        .map_err(|_| "binding bootstrap transaction unavailable")?;
    for &name in COLLECTIONS {
        database
            .create_collection(name)
            .session(&mut session)
            .await
            .map_err(|_| "binding collection creation failed; inspect and retry")?;
    }
    // An identical concurrent create can return success. The catalog outside
    // this transaction must still be empty before publishing our five names.
    if missing(database).await? != count {
        return Err("binding collection inventory changed during bootstrap");
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(count),
        CommitOutcome::Unknown(_) => Err("binding bootstrap commit unknown; inspect and retry"),
        _ => Err("binding bootstrap transaction failed"),
    }
}

pub(super) async fn apply(
    ledger: &Ledger,
    database: &Database,
    identity: &Identity,
) -> Result<Value> {
    let count = missing(database).await?;
    ledger.initialize().await?;
    if ledger.completed().await? {
        if count != 0 {
            return Err("completed binding collection bootstrap drift");
        }
        return Ok(json!({"migration": ID, "outcome": "already_completed"}));
    }
    let lease = ledger.claim(identity).await?;
    let result = create_all(database).await;
    ledger.finish(&lease, result).await?;
    Ok(json!({"migration": ID, "outcome": "completed", "created_collections": result?}))
}
