//! Account erasure completion evidence. The completed receipt's transaction commits one
//! identity-free row per receipt; only after that commit is the row claimed
//! and published as the checker's line. A replayed publication of the same
//! row prints an identical line, never a conflicting one.
use super::super::completion_rules::{
    completion_proof_kind, completion_publication, completion_receipt, CompletionProof,
    CompletionPublication, CompletionReceipt, DecodedCompletion, ReceiptObservation,
};
use super::super::DrainReceipt;
use super::checkpoint::Checkpoint;
use super::*;
use crate::store::account_deletions::{
    completion_sha256, read_record, COMPLETION_SHA256, DRAIN_EVIDENCE, RECORDS,
};
use futures_util::{TryStream, TryStreamExt};
use layer2_core::account_deletion::{
    AccountDeletionId, AccountDeletionStatus, ErasureCompletionEvidence as Evidence,
};
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, WriteConcern},
};
use sha2::{Digest as _, Sha256};

/// A publication claim older than this is presumed lost and claimed again.
const CLAIM_TIMEOUT_MS: i64 = 60_000;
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
    let result = match db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find(doc! {"published": false})
        .projection(doc! {"_id": 1})
        .await
    {
        Ok(cursor) => publish_rows(db, cursor).await,
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        tracing::warn!(parent: None, %error, "account erasure evidence publication sweep failed");
    }
}

async fn publish_rows(
    db: &Database,
    mut rows: impl TryStream<Ok = Document, Error = mongodb::error::Error> + Unpin,
) -> Result<(), mongodb::error::Error> {
    while let Some(row) = rows.try_next().await? {
        let Ok(id) = row.get_str("_id") else {
            tracing::warn!(parent: None, "account erasure evidence row has an invalid ID");
            continue;
        };
        if let Err(error) = claim_and_emit(db, id).await {
            tracing::warn!(parent: None, %error, "account erasure evidence publication deferred");
        }
    }
    Ok(())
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
// formal: core — Emit evidence only after validated membership in a completed receipt or its retained exact proof. | MongoDB and drain evidence codec | Use the actual stored proof and majority receipt, and save the exact legacy claim before publishing it. | store::account_erasure::completion_rules::completion_publication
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
    if !evidence.valid_for(id, committed_at) {
        tracing::warn!(
            parent: None,
            receipt_id = id,
            "account erasure evidence violates the committed drain contract"
        );
        return Ok(());
    }
    let proof = completion_sha256(id, committed_at, body);
    let kind = completion_proof_kind(
        row.contains_key(COMPLETION_SHA256),
        row.get_str(COMPLETION_SHA256).ok(),
        &proof,
    );
    if kind == CompletionProof::Invalid {
        tracing::warn!(parent: None, receipt_id = id, "account erasure evidence proof is invalid");
        return Ok(());
    }
    let receipt = db
        .collection::<Document>(RECORDS)
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::majority())
        .await?;
    let observed = classify_completion_receipt(receipt, committed_at);
    let publication = completion_publication(kind, observed);
    if publication == CompletionPublication::Hold {
        tracing::warn!(
            parent: None,
            receipt_id = id,
            "account erasure evidence completion timestamp is unverified"
        );
        return Ok(());
    }
    let mut exact_claim = doc! {
        "_id": id, "claim.token": &token, "published": false,
        "evidence": body, "committed_at": committed_at,
    };
    if publication == CompletionPublication::SaveProof {
        // Upgrade a pending row while its authoritative receipt is still available.
        let mut unproved_claim = exact_claim.clone();
        unproved_claim.insert(COMPLETION_SHA256, doc! {"$exists": false});
        let saved = rows
            .update_one(unproved_claim, doc! {"$set": {COMPLETION_SHA256: &proof}})
            .write_concern(WriteConcern::majority())
            .await?;
        if saved.matched_count != 1 {
            return Ok(());
        }
    }
    exact_claim.insert(COMPLETION_SHA256, proof);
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
    rows.update_one(exact_claim, doc! {"$set": {"published": true}})
        .await?;
    Ok(())
}

// formal: core — Classify the majority-read completion receipt. | BSON and receipt decoder | Keep absence, malformed rows, both status observations and the two original timestamps distinct. | store::account_erasure::completion_rules::completion_receipt
fn classify_completion_receipt(row: Option<Document>, committed_at: &str) -> CompletionReceipt {
    let observed = row
        .as_ref()
        .map(|row| row.get_str("status").ok().map(str::to_owned));
    let decoded = row.and_then(|row| read_record(row).ok());
    completion_receipt(
        observed.map(|stored_status| ReceiptObservation {
            stored_status: stored_status.as_deref(),
            decoded: decoded.as_ref().map(|receipt| DecodedCompletion {
                completed: receipt.status == AccountDeletionStatus::Completed,
                completed_at: receipt.completed_at.as_deref(),
            }),
        }),
        committed_at,
    )
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
pub(super) mod tests;
