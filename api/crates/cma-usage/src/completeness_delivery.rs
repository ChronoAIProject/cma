//! Store-side delivery for the completeness outbox.

use crate::{
    allocated_inventory::INVENTORY,
    allocated_project::{ProjectError, ProjectionTransaction},
    allocated_project_rules::projection_matched,
    allocated_stream_records::{encode, hash},
    completeness_contract::Statement,
    completeness_delivery_rules::{
        completeness_claim_identity, completeness_deadline, completeness_delivery_finish,
        completeness_delivery_page, completeness_receipt_custody, completeness_scoped_id,
        CompletenessDeliveryOutcome, CompletenessFinish, CompletenessReceiptFields,
        COMPLETENESS_LEASE_MS,
    },
    usage_outbox_rules::outbox_bytes_match,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct CompletenessAttempt {
    pub id: String,
    pub digest: String,
    pub payload: Vec<u8>,
    pub generation: i64,
    destination: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletenessReceipt {
    pub statement_id: String,
    pub receipt_id: String,
    pub statement_digest: String,
    pub accepted_at_ms: String,
    pub custody: String,
}

impl CompletenessReceipt {
    // formal: core — Bind the actual Serde receipt fields to the original attempt. | completeness_delivery_rules::completeness_receipt_custody
    pub fn validates(&self, attempt: &CompletenessAttempt) -> bool {
        completeness_receipt_custody(
            &CompletenessReceiptFields {
                statement: &self.statement_id,
                receipt: &self.receipt_id,
                digest: &self.statement_digest,
                accepted_at: &self.accepted_at_ms,
                custody: &self.custody,
            },
            &attempt.id,
            &attempt.digest,
        )
    }
}

pub type CompletenessResult = CompletenessDeliveryOutcome<CompletenessReceipt>;

// formal: core — Form the original BSON key using the established namespace digest. | allocated_stream_rules::allocated_digest_hex
pub fn outbox_id(namespace: &str, id: &str) -> Document {
    doc! {"usage_completeness_outbox_v1":format!("{}/{id}", hash(namespace.as_bytes()))}
}

// formal: core — Apply the checked deadline to the actual MongoDB clock. | completeness_delivery_rules::completeness_deadline
fn time_after(now: DateTime, delay: u32) -> DateTime {
    let observed = now.timestamp_millis();
    let deadline = completeness_deadline(observed, delay);
    // Match the legacy addition's overflow behavior for an out-of-range clock.
    DateTime::from_millis(deadline.unwrap_or_else(|| observed + i64::from(delay)))
}

// formal: core — Use the proved page plan and validate each actual scoped BSON key. | completeness_delivery_rules::completeness_delivery_page | completeness_delivery_rules::completeness_scoped_id
pub async fn delivery_page<T: ProjectionTransaction>(
    io: &T,
    enabled: bool,
    namespace: &str,
    after: &str,
) -> Result<Vec<String>, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    let Some(page) = completeness_delivery_page(enabled, namespace, after) else {
        return Ok(Vec::new());
    };
    let digest = hash(page.namespace.as_bytes());
    let prefix = format!("{digest}{}", page.separator);
    let lower = format!("{prefix}{}", page.after);
    let upper = format!("{digest}{}", page.upper_suffix);
    let mut cursor = io.collection(INVENTORY).find(doc! {
        "_id":{"$gt":{"usage_completeness_outbox_v1":lower},"$lt":{"usage_completeness_outbox_v1":upper}},
    }).sort(doc! {"_id":1}).projection(doc! {"_id":1}).limit(page.limit).await.map_err(Driver)?;
    let mut rows = Vec::new();
    while let Some(row) = cursor.try_next().await.map_err(Driver)? {
        let key = row
            .get_document("_id")
            .map_err(|_| Corrupt)?
            .get_str("usage_completeness_outbox_v1")
            .map_err(|_| Corrupt)?;
        let id = key.strip_prefix(&prefix).ok_or(Corrupt)?;
        if !completeness_scoped_id(key, &prefix, id) {
            return Err(Corrupt);
        }
        rows.push(id.into());
    }
    Ok(rows)
}

// formal: core — Bind the actual returned statement, namespace, digest and bytes to the claim. | completeness_delivery_rules::completeness_claim_identity | usage_outbox_rules::outbox_bytes_match
pub async fn claim<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    id: &str,
    destination: &str,
) -> Result<Option<CompletenessAttempt>, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    let now = DateTime::now();
    let row = io.collection(INVENTORY).find_one_and_update(doc! {
        "_id":outbox_id(namespace,id),"status":"pending",
        "$and":[{"$or":[{"destination":{"$exists":false}},{"destination":destination}]},
            {"$or":[{"due_at":{"$exists":false}},{"due_at":{"$lte":now}}]}],
    },doc! {"$inc":{"generation":1_i64},"$set":{"destination":destination,"due_at":time_after(now, COMPLETENESS_LEASE_MS)}})
        .return_document(ReturnDocument::After).await.map_err(Driver)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let payload = row
        .get_binary_generic("canonical")
        .map_err(|_| Corrupt)?
        .clone();
    let digest = row.get_str("digest").map_err(|_| Corrupt)?.to_owned();
    let value: Value = serde_json::from_slice(&payload).map_err(|_| Corrupt)?;
    let statement = Statement::from_value(value).map_err(|_| Corrupt)?;
    if !completeness_claim_identity(
        &statement.statement_id,
        id,
        &statement.producer_namespace,
        namespace,
        &hash(&payload),
        &digest,
    ) {
        return Err(Corrupt);
    }
    let canonical = serde_json_canonicalizer::to_vec(&statement).map_err(|_| Corrupt)?;
    if !outbox_bytes_match(&payload, &canonical) {
        return Err(Corrupt);
    }
    Ok(Some(CompletenessAttempt {
        id: id.into(),
        digest,
        payload,
        generation: row.get_i64("generation").map_err(|_| Corrupt)?,
        destination: destination.into(),
    }))
}

// formal: core — Apply the proved finish plan behind the original generation, destination and digest fence. | completeness_delivery_rules::completeness_delivery_finish | allocated_project_rules::projection_matched
pub async fn finish<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    attempt: &CompletenessAttempt,
    outcome: CompletenessResult,
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Conflict, Corrupt, Driver};
    let update = match completeness_delivery_finish(outcome) {
        CompletenessFinish::Accept(receipt) => {
            if !receipt.validates(attempt) {
                return Err(Corrupt);
            }
            doc! {"status":"accepted","receipt":encode(&receipt).map_err(|_| Corrupt)?}
        }
        CompletenessFinish::DueAfter(delay) => {
            doc! {"due_at":time_after(DateTime::now(), delay)}
        }
        CompletenessFinish::Hold => doc! {"status":"held"},
    };
    let result = io
        .collection(INVENTORY)
        .update_one(
            doc! {"_id":outbox_id(namespace,&attempt.id),"generation":attempt.generation,
            "destination":&attempt.destination,"digest":&attempt.digest,"status":"pending"},
            doc! {"$set":update},
        )
        .await
        .map_err(Driver)?;
    if !projection_matched(result.matched_count) {
        return Err(Conflict);
    }
    Ok(())
}
