//! Separate outbox delivery. V1 usage events and their cursors retain their own chain.
use super::*;
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use cma_usage::completeness_delivery::{frozen_statement, FrozenStatement, StatementIdentity};
use futures_util::{future::BoxFuture, TryStreamExt};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub(crate) struct CompletenessAttempt {
    pub id: String,
    pub digest: String,
    pub payload: Vec<u8>,
    pub generation: i64,
    destination: String,
    stream: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompletenessReceipt {
    pub statement_id: String,
    pub receipt_id: String,
    pub statement_digest: String,
    pub accepted_at_ms: String,
    pub custody: String,
}

impl CompletenessReceipt {
    pub(crate) fn validates(&self, attempt: &CompletenessAttempt) -> bool {
        self.statement_id == attempt.id
            && self.statement_digest == attempt.digest
            && self.custody == "persisted"
            && uuid::Uuid::parse_str(&self.receipt_id)
                .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == self.receipt_id)
            && self.accepted_at_ms.parse::<u64>().is_ok_and(|value| {
                value > 0 && value <= i64::MAX as u64 && value.to_string() == self.accepted_at_ms
            })
    }
}

pub(crate) enum CompletenessResult {
    Accepted(CompletenessReceipt),
    Retry(u64),
    WaitForPredecessor(u64),
    Hold,
    HoldStream,
}

impl CaptureStore {
    pub(crate) async fn completeness_delivery_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        if !self.completeness_enabled() {
            return Ok(vec![]);
        }
        let prefix = format!("{}/", hash(self.config.namespace.as_bytes()));
        let lower = format!("{prefix}{after}");
        let upper = format!("{}0", prefix.trim_end_matches('/'));
        let mut cursor = self.collection(INVENTORY).find(doc! {
            "_id":{"$gt":{"usage_completeness_outbox_v1":lower},"$lt":{"usage_completeness_outbox_v1":upper}},
            "status":"pending",
        }).sort(doc! {"_id":1}).projection(doc! {"_id":1}).limit(32).await.map_err(unavailable)?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            let id = row
                .get_document("_id")
                .map_err(|_| corrupt())?
                .get_str("usage_completeness_outbox_v1")
                .map_err(|_| corrupt())?;
            let id = id.strip_prefix(&prefix).ok_or_else(corrupt)?;
            if !uuid::Uuid::parse_str(id)
                .is_ok_and(|value| value.get_version_num() == 4 && value.to_string() == id)
            {
                return Err(corrupt());
            }
            rows.push(id.into());
        }
        Ok(rows)
    }

    pub(crate) async fn claim_completeness(
        &self,
        id: &str,
        destination: &str,
    ) -> Result<Option<CompletenessAttempt>, SandboxStoreError> {
        self.claim_completeness_at(id, destination, DateTime::now())
            .await
    }

    pub(in crate::store::sandbox_usage_export) async fn claim_completeness_at(
        &self,
        id: &str,
        destination: &str,
        now: DateTime,
    ) -> Result<Option<CompletenessAttempt>, SandboxStoreError> {
        self.completeness_delivery_transaction(
            (self, id, destination, now),
            |(store, id, destination, now), session| {
                Box::pin(store.claim_completeness_in(session, id, destination, *now))
            },
        )
        .await
    }

    async fn claim_completeness_in(
        &self,
        session: &mut ClientSession,
        id: &str,
        destination: &str,
        now: DateTime,
    ) -> Result<Option<CompletenessAttempt>, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let filter = doc! {
            "_id":outbox_id(&self.config.namespace,id),"status":"pending",
            "$and":[{"$or":[{"destination":{"$exists":false}},{"destination":destination}]},
                {"$or":[{"due_at":{"$exists":false}},{"due_at":{"$lte":now}}]}],
        };
        let rows = self.collection(INVENTORY);
        let Some(row) = rows
            .find_one(filter.clone())
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(None);
        };
        let attempt =
            decode_attempt(row, id, &self.config.namespace, destination).map_err(Domain)?;
        let stream = self.completeness_stream_key(&attempt.stream);
        let existing = rows
            .find_one(doc! {"_id":&stream})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if let Some(existing) = existing {
            let held = existing.get_bool("held").map_err(|_| Domain(corrupt()))?;
            let pending = match existing.get("statement_id") {
                None => None,
                Some(value) => Some(value.as_str().ok_or_else(|| Domain(corrupt()))?),
            };
            if !cma_usage::completeness_delivery::claim_statement_guard(held, pending, id) {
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
                    "due_at":DateTime::from_millis(now.timestamp_millis()+120_000),
                }},
            )
            .session(session)
            .await
            .map_err(Driver)?;
        if updated.matched_count != 1 {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        Ok(Some(attempt))
    }

    pub(in crate::store::sandbox_usage_export) async fn completeness_stream_held(
        &self,
        stream: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.collection(INVENTORY)
            .find_one(doc! {"_id": self.completeness_stream_key(stream)})
            .await
            .map_err(unavailable)?
            .map(|row| row.get_bool("held").map_err(|_| corrupt()))
            .transpose()
            .map(|held| held.unwrap_or(false))
    }

    pub(crate) async fn finish_completeness(
        &self,
        attempt: &CompletenessAttempt,
        result: CompletenessResult,
    ) -> Result<(), SandboxStoreError> {
        let (update, stream) = match result {
            CompletenessResult::Accepted(receipt) => {
                if !receipt.validates(attempt) {
                    return Err(corrupt());
                }
                (
                    doc! {"status":"accepted","receipt":records::encode(&receipt)?},
                    doc! {"$unset":{"statement_id":"","generation":""}},
                )
            }
            CompletenessResult::Retry(seconds)
            | CompletenessResult::WaitForPredecessor(seconds) => (
                doc! {"due_at":DateTime::from_millis(DateTime::now().timestamp_millis()+(seconds.clamp(1,3600)*1000) as i64)},
                if matches!(result, CompletenessResult::WaitForPredecessor(_)) {
                    doc! {"$unset":{"statement_id":"","generation":""}}
                } else {
                    doc! {"$set":{"generation":attempt.generation}}
                },
            ),
            CompletenessResult::Hold => (
                doc! {"status":"held"},
                doc! {"$unset":{"statement_id":"","generation":""}},
            ),
            CompletenessResult::HoldStream => (doc! {"status":"held"}, doc! {"$set":{"held":true}}),
        };
        self.completeness_delivery_transaction(
            (self, attempt, update, stream),
            |(store, attempt, update, stream), session| {
                Box::pin(store.finish_completeness_in(session, attempt, update, stream))
            },
        )
        .await
    }

    async fn finish_completeness_in(
        &self,
        session: &mut ClientSession,
        attempt: &CompletenessAttempt,
        update: &Document,
        stream_update: &Document,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let rows = self.collection(INVENTORY);
        let result = rows.update_one(doc! {
            "_id":outbox_id(&self.config.namespace,&attempt.id),"generation":attempt.generation,
            "destination":&attempt.destination,"digest":&attempt.digest,"status":"pending",
        },doc! {"$set":update}).session(&mut *session).await.map_err(Driver)?;
        if result.matched_count != 1 {
            return Err(Domain(SandboxStoreError::Conflict));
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
        if result.matched_count != 1 {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }

    fn completeness_stream_key(&self, stream: &str) -> Document {
        doc! {"usage_completeness_delivery_stream_v1":format!("{}/{stream}",hash(self.config.namespace.as_bytes()))}
    }

    async fn completeness_delivery_transaction<T, C>(
        &self,
        context: C,
        body: impl for<'a> FnOnce(
            &'a C,
            &'a mut ClientSession,
        ) -> BoxFuture<'a, Result<T, TransactionEventError>>,
    ) -> Result<T, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = match body(&context, &mut session).await {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(match error {
                    TransactionEventError::Domain(error) => error,
                    TransactionEventError::Driver(error) => unavailable(error),
                });
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(result),
            CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
        }
    }
}

fn decode_attempt(
    row: Document,
    id: &str,
    namespace: &str,
    destination: &str,
) -> Result<CompletenessAttempt, SandboxStoreError> {
    let payload = row.get_binary_generic("canonical").map_err(|_| corrupt())?;
    let digest = row.get_str("digest").map_err(|_| corrupt())?;
    let value: Value = serde_json::from_slice(payload).map_err(|_| corrupt())?;
    let statement = Statement::from_value(value).map_err(|_| corrupt())?;
    let encoded = serde_json_canonicalizer::to_vec(&statement).map_err(|_| corrupt())?;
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
    .ok_or_else(corrupt)?;
    // Statement validation fixes the order of allocated and measured positions.
    let stream = statement
        .positions
        .last()
        .ok_or_else(corrupt)?
        .stream_id
        .clone();
    Ok(CompletenessAttempt {
        id: id.into(),
        digest: digest.into(),
        payload: payload.to_vec(),
        generation: row
            .get_i64("generation")
            .ok()
            .and_then(|old| old.checked_add(1))
            .ok_or_else(corrupt)?,
        destination: destination.into(),
        stream,
    })
}
