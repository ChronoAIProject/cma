use super::*;
use crate::sandbox_usage_export::Receipt;
use crate::store::{
    sandbox_events::TransactionEventError,
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, CommitOutcome, TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};

mod cursor_v1;
use cursor_v1::StoredCursorV1;
#[cfg(test)]
pub(super) mod compatibility_tests;
use cma_usage::delivery_sweep::{delivery_head, DeliveryMember, DeliveryPage, DeliveryRead};
use cma_usage::opening_delivery::{
    delivery_claim, delivery_finish, DeliveryClaim, DeliveryFinish, DeliveryStatus as Status,
    PreviousDelivery,
};
use cma_usage::opening_replay::OpeningClaim;
use futures_util::TryStreamExt;
use layer2_core::operation_keys::DeterministicKeyTree;
use mongodb::{
    bson::{Bson, DateTime},
    options::ReturnDocument,
    ClientSession,
};
use serde::{Deserialize, Serialize};

const LEASE_MS: i64 = 120_000;

#[derive(Clone, Debug)]
pub(crate) struct DeliveryAttempt {
    pub event: FrozenUsageEvent,
    pub destination: String,
    pub attempt_id: String,
    pub generation: i64,
    pub audit: bool,
    pub opening: OpeningClaim,
    pub retained_receipt: Option<Receipt>,
}

pub(crate) type DeliveryOutcome = cma_usage::opening_delivery::DeliveryOutcome<Receipt>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u8,
    destination: String,
    attempt_id: String,
    generation: i64,
    lease_until: DateTime,
    due_at: DateTime,
    status: Status,
    reason: Option<String>,
    receipt: Option<Receipt>,
    cursor: Option<StoredCursorV1>,
}

impl MongoSandboxStore {
    pub(crate) fn usage_capture_store(&self) -> Option<CaptureStore> {
        self.usage_capture.clone()
    }
}

impl CaptureStore {
    /// Select distinct waiting stream keys before the ordinary inventory audit.
    /// The outbox supplies hints only. Check membership before attempting a claim.
    // formal: blocked — Read an ordered hint page using the first nonaccepted head and server timestamps. | MongoDB aggregation and server clock | Candidates carry no claim authority. | waiting_hint_keeps_the_oldest_nonaccepted_event
    pub(crate) async fn waiting_streams(
        &self,
        after: &str,
    ) -> Result<(Vec<String>, Option<String>), SandboxStoreError> {
        let mut cursor = self
            .collection(OUTBOX)
            .aggregate([
                doc! {"$match":{"stream_id":{"$gt":after},"delivery.status":{"$ne":"accepted"}}},
                doc! {"$sort":{"stream_id":1,"sequence":1}},
                doc! {"$group":{"_id":"$stream_id",
                    "status":{"$first":"$delivery.status"},"reason":{"$first":"$delivery.reason"},
                    "lease":{"$first":"$delivery.lease_until"},"due":{"$first":"$delivery.due_at"}
                }},
                doc! {"$match":{"$or":[
                    {"status":null},
                    {"status":"pending"},
                    {"status":"held","reason":{"$in":[
                        "invalid_contract","produced_at_in_future","opening_replay"
                    ]}}
                ],"$expr":{"$and":[
                    {"$lte":[{"$ifNull":["$lease",DateTime::from_millis(0)]},"$$NOW"]},
                    {"$lte":[{"$ifNull":["$due",DateTime::from_millis(0)]},"$$NOW"]}
                ]}}},
                doc! {"$sort":{"_id":1}},
                doc! {"$limit":32},
            ])
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        let mut streams = Vec::new();
        let mut tail = None;
        let mut count = 0;
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            let id = row.get_str("_id").map_err(|_| corrupt())?;
            count += 1;
            if count == 32 {
                tail = Some(id.to_owned());
            }
            streams.push(id.to_owned());
        }
        Ok((streams, tail))
    }

    // formal: blocked — Decode the actual allocated row or read measured membership at the same key. | MongoDB and BSON | delivery_visit checks the decoded identity and namespace. | waiting_hint_keeps_the_oldest_nonaccepted_event
    pub(crate) async fn delivery_member(
        &self,
        id: &str,
    ) -> Result<DeliveryMember, SandboxStoreError> {
        let allocated = self.collection(STREAMS)
            .find_one(doc! {"_id":id})
            .await
            .map_err(unavailable)?;
        if let Some(row) = allocated {
            let stream = records::Stream::read(&row)?;
            return Ok(DeliveryMember::Allocated { id: stream.id, namespace: stream.namespace });
        }
        self.measured_delivery_member(id).await
    }

    // formal: blocked — Read bounded inventory keys for the ordinary audit pass. | MongoDB ordered find | The page supplies keys, and delivery_visit checks each actual member. | typed_metadata_pages_use_id_index_and_never_decode_allocated_or_transport_records
    pub(crate) async fn export_streams(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        let mut cursor = self
            .collection(STREAMS)
            .find(doc! {"namespace":&self.config.namespace,"_id":{"$gt":after}})
            .sort(doc! {"_id":1})
            .limit(32)
            .await
            .map_err(unavailable)?;
        let mut streams = Vec::new();
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            streams.push(row.get_str("_id").map_err(|_| corrupt())?.to_owned());
        }
        streams.extend(self.measured_delivery_page(after).await?);
        streams.sort();
        streams.dedup();
        streams.truncate(32);
        Ok(streams)
    }

    pub(crate) async fn producer_blocked(
        &self,
        destination: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.bind_producer(destination).await
    }

    #[cfg(test)]
    pub(crate) async fn claim_delivery(
        &self,
        stream: &str,
        destination: &str,
    ) -> Result<Option<DeliveryAttempt>, SandboxStoreError> {
        self.claim_stream_event(stream, destination, DeliveryPage::Inventory, 0).await
    }

    // formal: blocked — Atomically claim the selected oldest row or initial audit with the existing fences. | MongoDB and BSON | delivery_head selects the read and delivery_claim selects the lease. | lease_takeover_rejects_stale_ack_and_keeps_frozen_bytes
    pub(crate) async fn claim_stream_event(
        &self,
        stream: &str,
        destination: &str,
        page: DeliveryPage,
        visited: u32,
    ) -> Result<Option<DeliveryAttempt>, SandboxStoreError> {
        if self.bind_producer(destination).await? || self.completeness_stream_held(stream).await? {
            return Ok(None);
        }
        let pending = self
            .collection(OUTBOX)
            .find_one(doc! {
                "stream_id":stream,"delivery.status":{"$ne":"accepted"}
            })
            .sort(doc! {"sequence":1})
            .await
            .map_err(unavailable)?;
        let (audit, row) = match delivery_head(page, visited, pending) {
            DeliveryRead::Pending(row) => (false, row),
            DeliveryRead::Skip => return Ok(None),
            DeliveryRead::Audit => match self
                .collection(OUTBOX)
                .find_one(doc! {"stream_id":stream})
                .sort(doc! {"sequence":-1})
                .await
                .map_err(unavailable)?
            {
                Some(row) => (true, row),
                None => return Ok(None),
            },
        };
        let event = FrozenUsageEvent::read(&row)?;
        if event.namespace != self.config.namespace {
            return Err(corrupt());
        }
        if event.sequence > 1 {
            let predecessor = self
                .collection(OUTBOX)
                .find_one(doc! {"stream_id":stream,"sequence":records::number(event.sequence - 1)?})
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?;
            if state(&predecessor)?.is_none_or(|state| state.status != Status::Accepted) {
                return Err(corrupt());
            }
        }
        let previous = state(&row)?;
        let observed = previous.as_ref().map(|state| PreviousDelivery {
            destination: &state.destination,
            status: state.status,
            generation: state.generation,
            reason: state.reason.as_deref(),
            has_receipt: state.receipt.is_some(),
            sequence: event.sequence,
            part: event.part,
            kind: event.kind.as_deref(),
        });
        let lease = match delivery_claim(observed.as_ref(), destination, audit) {
            DeliveryClaim::Skip => return Ok(None),
            DeliveryClaim::Corrupt => return Err(corrupt()),
            DeliveryClaim::Claim(lease) => lease,
        };
        let generation = lease.generation;
        let claim = DeterministicKeyTree::new(
            &event.stream_id,
            &event.event_id,
            u64::try_from(generation).map_err(|_| corrupt())?,
        );
        let attempt_id = payload::billing_id(&claim, "delivery-claim", destination);
        let next = State {
            version: 1,
            destination: destination.into(),
            attempt_id: attempt_id.clone(),
            generation,
            lease_until: DateTime::from_millis(0),
            due_at: DateTime::from_millis(0),
            status: lease.status,
            reason: lease.reason.map(str::to_owned),
            receipt: previous.as_ref().and_then(|v| v.receipt.clone()),
            cursor: previous.and_then(|v| v.cursor),
        };
        let old = row
            .get("delivery")
            .cloned()
            .unwrap_or_else(|| Bson::Document(doc! {"$exists":false}));
        let changed = self.collection(OUTBOX).find_one_and_update(doc! {
            "_id":&event.event_id,"digest":&event.digest,"payload":row.get("payload").ok_or_else(corrupt)?,
            "delivery":old,
            "$expr":{"$and":[
                {"$lte":[{"$ifNull":["$delivery.lease_until",DateTime::from_millis(0)]},
                    {"$dateSubtract":{"startDate":"$$NOW","unit":"second","amount":lease.pause_seconds}}]},
                {"$lte":[{"$ifNull":["$delivery.due_at",DateTime::from_millis(0)]},"$$NOW"]}
            ]}
        }, vec![doc! {"$set":{"delivery":{"$literal":records::encode(&next)?}}},doc! {"$set":{
            "delivery.lease_until":{"$dateAdd":{"startDate":"$$NOW","unit":"millisecond","amount":LEASE_MS}},
            "delivery.due_at":"$$NOW"
        }}]).return_document(ReturnDocument::After).await.map_err(unavailable)?;
        let Some(changed) = changed else {
            return Ok(None);
        };
        let written = state(&changed)?.ok_or_else(corrupt)?;
        if written.generation != generation || written.attempt_id != attempt_id {
            return Err(corrupt());
        }
        Ok(Some(DeliveryAttempt {
            event,
            destination: destination.into(),
            attempt_id,
            generation,
            audit: audit || next.receipt.is_some(),
            opening: lease.opening,
            retained_receipt: next.receipt,
        }))
    }

    pub(crate) async fn finish_delivery(
        &self,
        attempt: &DeliveryAttempt,
        outcome: DeliveryOutcome,
    ) -> Result<bool, SandboxStoreError> {
        if let DeliveryOutcome::Accepted(receipt) = &outcome {
            receipt.validate(&attempt.event).map_err(|_| corrupt())?;
            if attempt
                .retained_receipt
                .as_ref()
                .is_some_and(|old| old != receipt)
            {
                return Err(corrupt());
            }
        }
        let DeliveryFinish { claimed_status, status, reason, receipt, seconds } =
            delivery_finish(attempt.opening, outcome);
        let filter = doc! {
            "_id":&attempt.event.event_id,"digest":&attempt.event.digest,
            "delivery.version":1_i32,"delivery.destination":&attempt.destination,
            "delivery.attempt_id":&attempt.attempt_id,"delivery.generation":attempt.generation,
            "delivery.status":mongodb::bson::serialize_to_bson(&claimed_status).map_err(|_| corrupt())?,"$expr":{"$and":[
                {"$eq":[{"$type":"$_id"},"string"]},
                {"$eq":[{"$type":"$digest"},"string"]},
                {"$eq":[{"$type":"$delivery"},"object"]},
                {"$in":[{"$type":"$delivery.version"},["int","long"]]},
                {"$eq":[{"$type":"$delivery.destination"},"string"]},
                {"$eq":[{"$type":"$delivery.attempt_id"},"string"]},
                {"$in":[{"$type":"$delivery.generation"},["int","long"]]},
                {"$eq":[{"$type":"$delivery.status"},"string"]},
                {"$eq":[{"$type":"$delivery.lease_until"},"date"]},
                {"$gt":["$delivery.lease_until","$$NOW"]},
            ]}
        };
        let update = vec![doc! {"$set":{
            "delivery.status":{"$literal":mongodb::bson::serialize_to_bson(&status).map_err(|_| corrupt())?},
            "delivery.reason":{"$literal":mongodb::bson::serialize_to_bson(&reason).map_err(|_| corrupt())?},
            "delivery.receipt": if receipt.is_some() {
                Bson::Document(doc! {"$literal":mongodb::bson::serialize_to_bson(&receipt).map_err(|_| corrupt())?})
            } else { Bson::String("$delivery.receipt".into()) },
            "delivery.lease_until":"$$NOW",
            "delivery.due_at":{"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":seconds as i64}}
        }}];
        if status == Status::ProducerForbidden {
            return self.finish_forbidden(attempt, filter, update).await;
        }
        let updated = self
            .collection(OUTBOX)
            .update_one(filter, update)
            .await
            .map_err(unavailable)?;
        Ok(updated.matched_count == 1)
    }

    async fn finish_forbidden(
        &self,
        attempt: &DeliveryAttempt,
        filter: Document,
        update: Vec<Document>,
    ) -> Result<bool, SandboxStoreError> {
        use TransactionEventError::{Domain, Driver};
        for retry in 0..TRANSACTION_ATTEMPTS {
            retry_delay(retry).await;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            match self
                .finish_forbidden_in(&mut session, attempt, filter.clone(), update.clone())
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    let _ = session.abort_guarded().await;
                    return Ok(false);
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    match error {
                        Driver(error) if is_transient(&error) => continue,
                        Driver(error) => return Err(unavailable(error)),
                        Domain(error) => return Err(error),
                    }
                }
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    tracing::error!(
                        "usage producer authority refused; delivery is durably stopped"
                    );
                    return Ok(true);
                }
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error))
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn finish_forbidden_in(
        &self,
        session: &mut ClientSession,
        attempt: &DeliveryAttempt,
        filter: Document,
        update: Vec<Document>,
    ) -> Result<bool, TransactionEventError> {
        let updated = self
            .collection(OUTBOX)
            .update_one(filter, update)
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if updated.matched_count != 1 {
            return Ok(false);
        }
        self.forbid_producer(&attempt.destination, session).await?;
        Ok(true)
    }

    pub(crate) async fn event_digest(
        &self,
        stream: &str,
        sequence: u64,
    ) -> Result<Option<String>, SandboxStoreError> {
        let row = self
            .collection(OUTBOX)
            .find_one(doc! {"stream_id":stream,"sequence":records::number(sequence)?})
            .await
            .map_err(unavailable)?;
        row.map(|row| FrozenUsageEvent::read(&row).map(|event| event.digest))
            .transpose()
    }
}

#[cfg(test)]
pub(super) async fn exercise_expired_forbidden(capture: &CaptureStore, stream: &str) {
    let destination = "a".repeat(64);
    let claim = capture
        .claim_delivery(stream, &destination)
        .await
        .unwrap()
        .unwrap();
    let rows = capture.collection(OUTBOX);
    let event = doc! {"_id": &claim.event.event_id};
    let expired = DateTime::from_millis(0);
    rows.update_one(
        event.clone(),
        doc! {"$set": {"delivery.lease_until": expired, "delivery.due_at": expired}},
    )
    .await
    .unwrap();
    let successor = capture
        .claim_delivery(stream, &destination)
        .await
        .unwrap()
        .unwrap();
    assert!(successor.generation > claim.generation);
    let before = rows.find_one(event.clone()).await.unwrap().unwrap();
    let producers = capture.collection(INVENTORY);
    let producer = doc! {"_id": {"usage_transport_namespace": capture.namespace()}};
    let producer_before = producers.find_one(producer.clone()).await.unwrap().unwrap();

    assert!(!capture
        .finish_delivery(&claim, DeliveryOutcome::ProducerForbidden)
        .await
        .unwrap());
    assert_eq!(rows.find_one(event).await.unwrap().unwrap(), before);
    assert_eq!(
        producers.find_one(producer).await.unwrap().unwrap(),
        producer_before
    );
    assert!(!capture.producer_blocked(&destination).await.unwrap());
    super::producer::exercise_malformed_forbidden(capture, &successor).await;
}

fn state(row: &Document) -> Result<Option<State>, SandboxStoreError> {
    let Some(value) = row.get("delivery") else {
        return Ok(None);
    };
    let state: State =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| corrupt())?;
    if state.version != 1
        || state.generation < 1
        || (state.status == Status::Accepted && state.receipt.is_none())
        || !uuid::Uuid::parse_str(&state.attempt_id).is_ok_and(|v| v.get_version_num() == 4)
        || state.destination.len() != 64
    {
        return Err(corrupt());
    }
    if let Some(receipt) = &state.receipt {
        receipt
            .validate(&FrozenUsageEvent::read(row)?)
            .map_err(|_| corrupt())?;
    }
    Ok(Some(state))
}
