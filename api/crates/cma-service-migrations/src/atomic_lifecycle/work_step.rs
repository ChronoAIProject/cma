//! Remove the settled legacy work step. The current strict Sandbox reader has
//! no `record.work.step` and refuses a row that still carries one.

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};

use crate::{database_error, effects, schema, Result, IO};

use super::convergence::SANDBOXES;

const BATCH: i64 = 128;

/// Only the exact settled step is removed. A pending legacy step stays for
/// convergence or operator reconciliation. A sealed retirement receipt hashes
/// its original record, including this step, so that record is never rewritten.
pub(super) fn settled() -> Document {
    doc! {
        "record.work.step": {"kind": "none"},
        "channel_retirement_finalization": {"$exists": false},
        "channel_history_seal": {"$exists": false},
    }
}

/// Covers rows converged by this migration and rows from an earlier
/// completed apply, whose convergence wrote the settled step.
pub(super) async fn ready(db: &Database) -> Result<bool> {
    crate::inspect(async {
        schema::absent(db, SANDBOXES, settled())
            .await
            .map_err(database_error)
    })
    .await
}

pub(super) async fn apply(db: &Database) -> Result<()> {
    let rows = db.collection::<Document>(SANDBOXES);
    let mut changed = 0;
    let mut after = None;
    loop {
        let mut filter = settled();
        if let Some(after) = after {
            filter.insert("_id", doc! {"$gt": after});
        }
        let batch: Vec<Document> = rows
            .find(filter)
            .projection(doc! {"_id": 1})
            .sort(doc! {"_id": 1})
            .limit(BATCH)
            .max_time(IO)
            .await
            .map_err(database_error)?
            .try_collect()
            .await
            .map_err(database_error)?;
        let Some(last) = batch.last() else { break };
        after = last.get("_id").cloned();
        let ids: Vec<Bson> = batch
            .iter()
            .filter_map(|row| row.get("_id").cloned())
            .collect();
        let mut filter = settled();
        filter.insert("_id", doc! {"$in": ids});
        changed += effects::fenced_transaction(db, "remove settled work step", async |session| {
            let result = rows
                .update_many(filter, doc! {"$unset": {"record.work.step": ""}})
                .session(session)
                .await
                .map_err(database_error)?;
            Ok(result.modified_count)
        })
        .await?;
    }
    tracing::info!(changed, "Settled legacy work step removal finished");
    Ok(())
}
