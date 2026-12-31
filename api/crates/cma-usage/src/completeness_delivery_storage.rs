//! Fenced delivery for retained completeness statements.

use crate::{
    allocated_inventory::INVENTORY,
    allocated_project::{ProjectError, ProjectionTransaction},
    allocated_project_rules::{projection_finish, projection_matched},
    allocated_stream_records::{encode, hash},
    completeness_contract::Statement,
    completeness_delivery::{
        claim_statement_guard, frozen_statement, FrozenStatement, StatementIdentity,
    },
    completeness_delivery_rules::{
        completeness_deadline, completeness_delivery_finish, completeness_delivery_page,
        completeness_next_generation, completeness_receipt_custody, completeness_scoped_id,
        completeness_stream_restriction, CompletenessDeliveryOutcome, CompletenessFinish,
        CompletenessReceiptFields, COMPLETENESS_LEASE_MS,
    },
};
use futures_util::{future::BoxFuture, TryStreamExt};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod publication;
pub use publication::MinuteOutcome;

#[derive(Clone, Debug)]
pub struct CompletenessAttempt {
    pub id: String,
    pub digest: String,
    pub payload: Vec<u8>,
    pub generation: i64,
    destination: String,
    stream: String,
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

pub struct CompletenessStorage<'a, T: ProjectionTransaction> {
    io: &'a T,
    namespace: &'a str,
}

impl<'a, T: ProjectionTransaction> CompletenessStorage<'a, T> {
    // formal: no decision — Borrow the original collection owner and namespace.
    pub fn new(io: &'a T, namespace: &'a str) -> Self {
        Self { io, namespace }
    }

    // formal: core — Use the proved page plan and validate each actual scoped BSON key. | completeness_delivery_rules::completeness_delivery_page | completeness_delivery_rules::completeness_scoped_id
    pub async fn delivery_page(
        &self,
        enabled: bool,
        after: &str,
    ) -> Result<Vec<String>, ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        let Some(page) = completeness_delivery_page(enabled, self.namespace, after) else {
            return Ok(Vec::new());
        };
        let digest = hash(page.namespace.as_bytes());
        let prefix = format!("{digest}{}", page.separator);
        let lower = format!("{prefix}{}", page.after);
        let upper = format!("{digest}{}", page.upper_suffix);
        let mut cursor = self.io.collection(INVENTORY).find(doc! {
            "_id":{"$gt":{"usage_completeness_outbox_v1":lower},"$lt":{"usage_completeness_outbox_v1":upper}}, "status":"pending",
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

    // formal: core — Read the MongoDB clock before attempting the original same-session claim. | completeness_delivery_rules::completeness_deadline
    pub async fn claim(
        &self,
        id: &str,
        destination: &str,
    ) -> Result<Option<CompletenessAttempt>, ProjectError<T::FenceError>> {
        self.claim_at(id, destination, DateTime::now()).await
    }

    // formal: core — Claim at the original supplied clock with the same transaction and retained statement guard. | completeness_delivery::claim_statement_guard
    pub async fn claim_at(
        &self,
        id: &str,
        destination: &str,
        now: DateTime,
    ) -> Result<Option<CompletenessAttempt>, ProjectError<T::FenceError>> {
        self.transaction(
            (self, id, destination, now),
            |(store, id, destination, now), session| {
                Box::pin(store.claim_completeness_in(session, id, destination, *now))
            },
        )
        .await
    }

    // formal: core — Bind frozen statement bytes and current stream custody inside the original MongoDB session. | completeness_delivery::frozen_statement | completeness_delivery::claim_statement_guard | allocated_project_rules::projection_matched
    async fn claim_completeness_in(
        &self,
        session: &mut ClientSession,
        id: &str,
        destination: &str,
        now: DateTime,
    ) -> Result<Option<CompletenessAttempt>, ProjectError<T::FenceError>> {
        use ProjectError::{Conflict, Corrupt, Driver};
        let filter = doc! {
            "_id":outbox_id(self.namespace,id),"status":"pending",
            "$and":[{"$or":[{"destination":{"$exists":false}},{"destination":destination}]},
                {"$or":[{"due_at":{"$exists":false}},{"due_at":{"$lte":now}}]}],
        };
        let rows = self.io.collection(INVENTORY);
        let Some(row) = rows
            .find_one(filter.clone())
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(None);
        };
        let attempt = decode_attempt(row, id, self.namespace, destination)?;
        let stream = self.completeness_stream_key(&attempt.stream);
        let existing = rows
            .find_one(doc! {"_id":&stream})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if let Some(existing) = existing {
            let held = existing.get_bool("held").map_err(|_| Corrupt)?;
            let pending = match existing.get("statement_id") {
                None => None,
                Some(value) => Some(value.as_str().ok_or(Corrupt)?),
            };
            if !claim_statement_guard(held, pending, id) {
                return Ok(None);
            }
        }
        // Keep the same statement at the front across restarts and ambiguous
        // replies. A claim and a stream hold write the same fence in MongoDB.
        rows.update_one(
            doc! {"_id":&stream},
            doc! {
                "$setOnInsert":{"document_schema_version":1_i64,"held":false},
                "$set":{"statement_id":&attempt.id,"generation":attempt.generation},
            },
        )
        .upsert(true)
        .session(&mut *session)
        .await
        .map_err(Driver)?;
        let updated = rows
            .update_one(
                filter,
                doc! {"$set":{
                    "generation":attempt.generation,"destination":destination,
                    "due_at":time_after(now, COMPLETENESS_LEASE_MS),
                }},
            )
            .session(session)
            .await
            .map_err(Driver)?;
        if !projection_matched(updated.matched_count) {
            return Err(Conflict);
        }
        Ok(Some(attempt))
    }

    // formal: core — Decode the actual retained stream restriction, including absent and malformed rows. | completeness_delivery_rules::completeness_stream_restriction
    pub async fn stream_held(&self, stream: &str) -> Result<bool, ProjectError<T::FenceError>> {
        let row = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id": self.completeness_stream_key(stream)})
            .await
            .map_err(ProjectError::Driver)?;
        completeness_stream_restriction(row.as_ref().map(|row| row.get_bool("held").ok()))
            .ok_or(ProjectError::Corrupt)
    }

    // formal: core — Make the exact statement and stream changes in one MongoDB transaction. | completeness_delivery_rules::completeness_delivery_finish | completeness_delivery_rules::completeness_receipt_custody
    pub async fn finish(
        &self,
        attempt: &CompletenessAttempt,
        outcome: CompletenessResult,
    ) -> Result<(), ProjectError<T::FenceError>> {
        use ProjectError::Corrupt;
        let clear = doc! {"$unset":{"statement_id":"","generation":""}};
        let (update, stream) = match completeness_delivery_finish(outcome) {
            CompletenessFinish::Accept(receipt) => {
                if !receipt.validates(attempt) {
                    return Err(Corrupt);
                }
                (
                    doc! {"status":"accepted","receipt":encode(&receipt).map_err(|_| Corrupt)?},
                    clear,
                )
            }
            CompletenessFinish::DueAfter { delay, release } => (
                doc! {"due_at":time_after(DateTime::now(), delay)},
                if release {
                    clear
                } else {
                    doc! {"$set":{"generation":attempt.generation}}
                },
            ),
            CompletenessFinish::Hold => (doc! {"status":"held"}, clear),
            CompletenessFinish::HoldStream => (doc! {"status":"held"}, doc! {"$set":{"held":true}}),
        };
        self.transaction(
            (self, attempt, update, stream),
            |(store, attempt, update, stream), session| {
                Box::pin(store.finish_completeness_in(session, attempt, update, stream))
            },
        )
        .await
    }

    // formal: core — Gate both transactional updates on their actual matched counts. | allocated_project_rules::projection_matched
    async fn finish_completeness_in(
        &self,
        session: &mut ClientSession,
        attempt: &CompletenessAttempt,
        update: &Document,
        stream_update: &Document,
    ) -> Result<(), ProjectError<T::FenceError>> {
        use ProjectError::{Conflict, Driver};
        let rows = self.io.collection(INVENTORY);
        let result = rows
            .update_one(
                doc! {
                    "_id":outbox_id(self.namespace,&attempt.id),"generation":attempt.generation,
                    "destination":&attempt.destination,"digest":&attempt.digest,"status":"pending",
                },
                doc! {"$set":update},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if !projection_matched(result.matched_count) {
            return Err(Conflict);
        }
        let result = rows
            .update_one(
                doc! {
                    "_id":self.completeness_stream_key(&attempt.stream),
                    "statement_id":&attempt.id,"generation":attempt.generation,"held":false,
                },
                stream_update.clone(),
            )
            .session(session)
            .await
            .map_err(Driver)?;
        if !projection_matched(result.matched_count) {
            return Err(Conflict);
        }
        Ok(())
    }

    // formal: core — Retain the original namespace digest and actual stream key. | allocated_stream_rules::allocated_digest_hex
    fn completeness_stream_key(&self, stream: &str) -> Document {
        doc! {"usage_completeness_delivery_stream_v1":format!("{}/{stream}",hash(self.namespace.as_bytes()))}
    }

    // formal: core — Use the guarded MongoDB session and the exact commit, retry and refusal outcomes. | allocated_project_rules::projection_finish
    async fn transaction<R, C>(
        &self,
        context: C,
        body: impl for<'s> FnOnce(
            &'s C,
            &'s mut ClientSession,
        ) -> BoxFuture<'s, Result<R, ProjectError<T::FenceError>>>,
    ) -> Result<R, ProjectError<T::FenceError>> {
        use ProjectError::{Conflict, Driver};
        let mut session = self.io.client().start_session().await.map_err(Driver)?;
        self.io.start(&mut session).await.map_err(Driver)?;
        let result = match body(&context, &mut session).await {
            Ok(result) => result,
            Err(error) => {
                self.io.abort(&mut session).await;
                return Err(error);
            }
        };
        projection_finish(self.io.commit(&mut session).await, true)
            .ok_or(Conflict)?
            .map_err(Driver)?;
        Ok(result)
    }
}

// formal: core — Decode the immutable canonical statement and derive the exact stored generation successor. | completeness_delivery::frozen_statement | completeness_delivery_rules::completeness_next_generation
fn decode_attempt<E>(
    row: Document,
    id: &str,
    namespace: &str,
    destination: &str,
) -> Result<CompletenessAttempt, ProjectError<E>> {
    use ProjectError::Corrupt;
    let payload = row.get_binary_generic("canonical").map_err(|_| Corrupt)?;
    let digest = row.get_str("digest").map_err(|_| Corrupt)?;
    let value: Value = serde_json::from_slice(payload).map_err(|_| Corrupt)?;
    let statement = Statement::from_value(value).map_err(|_| Corrupt)?;
    let encoded = serde_json_canonicalizer::to_vec(&statement).map_err(|_| Corrupt)?;
    let computed_digest = hash(payload);
    let payload = frozen_statement(
        StatementIdentity {
            id: id.as_bytes(),
            namespace: namespace.as_bytes(),
        },
        FrozenStatement {
            identity: StatementIdentity {
                id: statement.statement_id.as_bytes(),
                namespace: statement.producer_namespace.as_bytes(),
            },
            digest: digest.as_bytes(),
            computed_digest: computed_digest.as_bytes(),
            canonical: payload,
            encoded: &encoded,
        },
    )
    .ok_or(Corrupt)?;
    // Statement validation fixes the order of allocated and measured positions.
    let stream = statement.positions.last().ok_or(Corrupt)?.stream_id.clone();
    Ok(CompletenessAttempt {
        id: id.into(),
        digest: digest.into(),
        payload: payload.to_vec(),
        generation: completeness_next_generation(row.get_i64("generation").ok()).ok_or(Corrupt)?,
        destination: destination.into(),
        stream,
    })
}
