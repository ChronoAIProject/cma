//! F17 completion evidence. The completed receipt's transaction commits one
//! identity-free row per receipt; only after that commit is the row claimed
//! and published as the checker's line. A replayed publication of the same
//! row prints an identical line, never a conflicting one.
use super::super::DrainReceipt;
use super::checkpoint::Checkpoint;
use super::*;
use crate::store::account_deletions::DRAIN_EVIDENCE;
use futures_util::TryStreamExt;
use layer2_core::account_deletion::AccountDeletionId;
use mongodb::bson::{doc, Document};
use sha2::{Digest as _, Sha256};

/// A publication claim older than this is presumed lost and claimed again.
const CLAIM_TIMEOUT_MS: i64 = 60_000;

#[derive(serde::Serialize, serde::Deserialize)]
struct Evidence {
    receipt_id: String,
    sandbox_ids_sha256: String,
    started_at_ms: i64,
    deadline_at_ms: i64,
    deadline_reached_at_ms: i64,
    qualified_minimum_ms: i64,
    fence_recheck_new_rows: u64,
}

/// The completion checkpoint: the drain that governed the receipt and the
/// digest of its pre-erasure Sandbox set, with no resource identity.
pub(super) fn completion(
    deletion: &AccountDeletion,
    checkpoint: &Checkpoint,
    drain: &DrainReceipt,
) -> ErasureCheckpoint {
    let mut ids = checkpoint.sandbox_ids.clone();
    ids.sort();
    ids.dedup();
    let scope = serde_json::to_string(&ids).expect("Sandbox IDs serialize");
    let evidence = Evidence {
        receipt_id: deletion.id.as_str().to_owned(),
        sandbox_ids_sha256: format!("{:x}", Sha256::digest(scope.as_bytes())),
        started_at_ms: drain.started_at_ms,
        deadline_at_ms: drain.deadline_at_ms,
        deadline_reached_at_ms: drain.reached_at_ms,
        qualified_minimum_ms: drain.qualified_ms,
        // The barrier completes only on a recheck that installed no new fence.
        fence_recheck_new_rows: 0,
    };
    ErasureCheckpoint(serde_json::to_string(&evidence).expect("evidence serializes"))
}

/// Claim and publish this receipt's committed evidence, if still unpublished.
pub(super) async fn publish(db: &Database, id: &AccountDeletionId) {
    if let Err(error) = claim_and_emit(db, id.as_str()).await {
        tracing::warn!(parent: None, %error, "account erasure evidence publication deferred");
    }
}

/// Publish every committed evidence row a crash or failure left unpublished.
pub(crate) async fn publish_unpublished(db: &Database) {
    let ids: Vec<String> = match db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find(doc! {"published": false})
        .projection(doc! {"_id": 1})
        .await
    {
        Ok(cursor) => cursor
            .try_collect::<Vec<_>>()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
            .collect(),
        Err(_) => return,
    };
    for id in ids {
        if let Err(error) = claim_and_emit(db, &id).await {
            tracing::warn!(parent: None, %error, "account erasure evidence publication deferred");
        }
    }
}

/// Retry publication every `interval` until `shutdown`, so an abandoned claim
/// is published once it expires even when no receipt completes again.
pub(crate) async fn publish_until(
    db: &Database,
    interval: std::time::Duration,
    shutdown: impl std::future::Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    let mut cadence = tokio::time::interval(interval);
    cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = &mut shutdown => return,
            _ = cadence.tick() => publish_unpublished(db).await,
        }
    }
}

/// Claim one unpublished row under a unique token, emit its committed line,
/// and acknowledge it only under that same token.
async fn claim_and_emit(db: &Database, id: &str) -> Result<(), mongodb::error::Error> {
    let rows = db.collection::<Document>(DRAIN_EVIDENCE);
    let now = mongodb::bson::DateTime::now();
    let stale = mongodb::bson::DateTime::from_millis(now.timestamp_millis() - CLAIM_TIMEOUT_MS);
    let token = uuid::Uuid::new_v4().simple().to_string();
    let Some(row) = rows
        .find_one_and_update(
            doc! {"_id": id, "published": false,
            // A claim from before token binding was a bare timestamp.
            "$or": [{"claim": null}, {"claim.at": {"$lt": stale}},
                {"claim": {"$type": "date", "$lt": stale}}]},
            doc! {"$set": {"claim": {"token": &token, "at": now}}},
        )
        .await?
    else {
        return Ok(());
    };
    let (Ok(body), Ok(committed_at)) = (row.get_str("evidence"), row.get_str("committed_at"))
    else {
        tracing::warn!(parent: None, receipt_id = id, "account erasure evidence is unreadable");
        return Ok(());
    };
    let Ok(evidence) = serde_json::from_str::<Evidence>(body) else {
        tracing::warn!(parent: None, receipt_id = id, "account erasure evidence is unreadable");
        return Ok(());
    };
    tracing::info!(
        target: "account_erasure",
        parent: None,
        receipt_id = %evidence.receipt_id,
        sandbox_ids_sha256 = %evidence.sandbox_ids_sha256,
        started_at_ms = evidence.started_at_ms,
        deadline_at_ms = evidence.deadline_at_ms,
        deadline_reached_at_ms = evidence.deadline_reached_at_ms,
        qualified_minimum_ms = evidence.qualified_minimum_ms,
        fence_recheck_new_rows = evidence.fence_recheck_new_rows,
        committed_at = %committed_at,
        "account_erasure_transaction_drain_committed"
    );
    rows.update_one(
        doc! {"_id": id, "claim.token": &token},
        doc! {"$set": {"published": true}},
    )
    .await?;
    Ok(())
}
