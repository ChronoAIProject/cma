//! MongoDB custody of allocated usage delivery attempts.

use crate::{
    allocated_delivery_rules::{
        delivery_claim_generation, delivery_claim_is_audit, delivery_claim_key,
        delivery_claim_read, delivery_claim_readback, delivery_finish, delivery_predecessor,
        delivery_predecessor_accepted, delivery_retained_receipt, delivery_sorted_streams,
        delivery_state_header, DeliveryClaimGeneration, DeliveryClaimRead, DeliveryFinish,
        DeliveryFinishEffect, DeliveryStateHeader, DeliveryStatus, PreviousDelivery,
    },
    allocated_outbox::FrozenUsageEvent,
    allocated_payload::billing_id,
    allocated_producer,
    allocated_project::{
        ProjectError, ProjectionTransaction, OUTBOX, PROJECTION_ATTEMPTS, STREAMS,
    },
    allocated_project_rules::{projection_delay, projection_finish, projection_matched},
    allocated_stream_records::{encode, number, Stream},
    allocated_transport::Receipt,
    measured_delivery_plan::measured_delivery_stream,
    StoredCursorV1,
};
use cma_types::operation_keys::DeterministicKeyTree;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    error::Error as MongoError,
    options::ReturnDocument,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::time::Duration;

const LEASE_MS: i64 = 120_000;

#[derive(Clone, Debug)]
pub struct DeliveryAttempt {
    pub event: FrozenUsageEvent,
    pub destination: String,
    pub attempt_id: String,
    pub generation: i64,
    pub audit: bool,
    pub retained_receipt: Option<Receipt>,
}

pub type DeliveryOutcome = DeliveryFinish<Receipt>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename = "State", deny_unknown_fields)]
pub struct StoredDeliveryState {
    version: u8,
    destination: String,
    attempt_id: String,
    generation: i64,
    lease_until: DateTime,
    due_at: DateTime,
    status: DeliveryStatus,
    reason: Option<String>,
    receipt: Option<Receipt>,
    cursor: Option<StoredCursorV1>,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "DeliveryStatus",
    rename = "Status",
    rename_all = "snake_case"
)]
enum StatusWire {
    Pending,
    Accepted,
    Held,
    ProducerForbidden,
}

impl Serialize for DeliveryStatus {
    // formal: no decision — Serialize the status with its original Serde names.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StatusWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DeliveryStatus {
    // formal: no decision — Deserialize the status with its original Serde names.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StatusWire::deserialize(deserializer)
    }
}

#[async_trait::async_trait]
pub trait AllocatedDeliverySource: ProjectionTransaction {
    fn duplicate_key(&self, error: &MongoError) -> bool;
    async fn measured_page(&self, after: &str) -> Result<Vec<String>, Self::FenceError>;
}

// formal: core — Use the actual allocated and measured pages and validate owner namespace before merging. | allocated_delivery_rules::delivery_sorted_streams
pub async fn export_streams<T: AllocatedDeliverySource>(
    io: &T,
    namespace: &str,
    after: &str,
) -> Result<Vec<String>, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver, Fence};

    let mut cursor = io
        .collection(STREAMS)
        .find(doc! {"namespace":namespace,"_id":{"$gt":after}})
        .sort(doc! {"_id":1})
        .limit(32)
        .await
        .map_err(Driver)?;
    let mut streams = Vec::new();
    while let Some(row) = cursor.try_next().await.map_err(Driver)? {
        let stream = Stream::read(&row).map_err(|_| Corrupt)?;
        if !measured_delivery_stream(namespace, &stream.namespace) {
            return Err(Corrupt);
        }
        streams.push(stream.id);
    }
    let measured = io.measured_page(after).await.map_err(Fence)?;
    Ok(delivery_sorted_streams(&streams, &measured)
        .into_iter()
        .map(str::to_owned)
        .collect())
}

// formal: core — Prove the next delivery generation and bind the yielded driver row to its exact key. | allocated_delivery_rules::delivery_claim_generation
pub async fn claim_delivery<T: AllocatedDeliverySource>(
    io: &T,
    namespace: &str,
    stream: &str,
    destination: &str,
) -> Result<Option<DeliveryAttempt>, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    if allocated_producer::bind_producer(io, namespace, destination, |error| {
        io.duplicate_key(error)
    })
    .await?
        || crate::completeness_delivery_storage::CompletenessStorage::new(io, namespace)
            .stream_held(stream)
            .await?
    {
        return Ok(None);
    }
    let pending = io
        .collection(OUTBOX)
        .find_one(doc! {"stream_id":stream,"delivery.status":{"$ne":"accepted"}})
        .sort(doc! {"sequence":1})
        .await
        .map_err(Driver)?;
    let (row, audit) = match delivery_claim_read(pending) {
        DeliveryClaimRead::Pending(row) => (row, false),
        DeliveryClaimRead::Latest => {
            let Some(row) = io
                .collection(OUTBOX)
                .find_one(doc! {"stream_id":stream})
                .sort(doc! {"sequence":-1})
                .await
                .map_err(Driver)?
            else {
                return Ok(None);
            };
            (row, true)
        }
    };
    let event = FrozenUsageEvent::read(&row).map_err(|_| Corrupt)?;
    if !measured_delivery_stream(namespace, &event.namespace) {
        return Err(Corrupt);
    }
    if let Some(previous) = delivery_predecessor(event.sequence) {
        let predecessor = io
            .collection(OUTBOX)
            .find_one(doc! {"stream_id":stream,"sequence":number(previous).map_err(|_| Corrupt)?})
            .await
            .map_err(Driver)?
            .ok_or(Corrupt)?;
        if !delivery_predecessor_accepted(
            state(&predecessor)
                .map_err(|_| Corrupt)?
                .map(|state| state.status),
        ) {
            return Err(Corrupt);
        }
    }
    let previous = state(&row).map_err(|_| Corrupt)?;
    let coordinates = previous.as_ref().map(|state| PreviousDelivery {
        destination: &state.destination,
        status: state.status,
        generation: state.generation,
    });
    let generation = match delivery_claim_generation(coordinates.as_ref(), destination, audit) {
        DeliveryClaimGeneration::Skip => return Ok(None),
        DeliveryClaimGeneration::Corrupt => return Err(Corrupt),
        DeliveryClaimGeneration::Claim(generation) => generation,
    };
    let (claim_stream, claim_event, claim_generation) =
        delivery_claim_key(&event.stream_id, &event.event_id, generation).ok_or(Corrupt)?;
    let claim = DeterministicKeyTree::new(claim_stream, claim_event, claim_generation);
    let attempt_id = billing_id(&claim, "delivery-claim", destination);
    let next = StoredDeliveryState {
        version: 1,
        destination: destination.into(),
        attempt_id: attempt_id.clone(),
        generation,
        lease_until: DateTime::from_millis(0),
        due_at: DateTime::from_millis(0),
        status: DeliveryStatus::Pending,
        reason: None,
        receipt: previous.as_ref().and_then(|state| state.receipt.clone()),
        cursor: previous.and_then(|state| state.cursor),
    };
    let old = row
        .get("delivery")
        .cloned()
        .unwrap_or_else(|| Bson::Document(doc! {"$exists":false}));
    let changed = io.collection(OUTBOX).find_one_and_update(doc! {
            "_id":&event.event_id,"digest":&event.digest,"payload":row.get("payload").ok_or(Corrupt)?,
            "delivery":old,
            "$expr":{"$and":[
                {"$lte":[{"$ifNull":["$delivery.lease_until",DateTime::from_millis(0)]},"$$NOW"]},
                {"$lte":[{"$ifNull":["$delivery.due_at",DateTime::from_millis(0)]},"$$NOW"]}
            ]}
        }, vec![doc! {"$set":{"delivery":{"$literal":encode(&next).map_err(|_| Corrupt)?}}},doc! {"$set":{
            "delivery.lease_until":{"$dateAdd":{"startDate":"$$NOW","unit":"millisecond","amount":LEASE_MS}},
            "delivery.due_at":"$$NOW"
        }}]).return_document(ReturnDocument::After).await.map_err(Driver)?;
    let Some(changed) = changed else {
        return Ok(None);
    };
    let written = state(&changed).map_err(|_| Corrupt)?.ok_or(Corrupt)?;
    if !delivery_claim_readback(
        written.generation,
        &written.attempt_id,
        generation,
        &attempt_id,
    ) {
        return Err(Corrupt);
    }
    Ok(Some(DeliveryAttempt {
        event,
        destination: destination.into(),
        attempt_id,
        generation,
        audit: delivery_claim_is_audit(audit, next.receipt.is_some()),
        retained_receipt: next.receipt,
    }))
}

// formal: core — Validate receipt custody and choose exactly the original one-write or transactional finish. | allocated_delivery_rules::delivery_finish
pub async fn finish_delivery<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    attempt: &DeliveryAttempt,
    outcome: DeliveryOutcome,
) -> Result<bool, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    if let DeliveryOutcome::Accepted(receipt) = &outcome {
        receipt.validate(&attempt.event).map_err(|_| Corrupt)?;
        let retained = attempt.retained_receipt.as_ref().map(Receipt::fields);
        if !delivery_retained_receipt(retained.as_ref(), receipt.fields()) {
            return Err(Corrupt);
        }
    }
    let plan = delivery_finish(outcome);
    let filter = doc! {
        "_id":&attempt.event.event_id,"digest":&attempt.event.digest,
        "delivery.version":1_i32,"delivery.destination":&attempt.destination,
        "delivery.attempt_id":&attempt.attempt_id,"delivery.generation":attempt.generation,
        "delivery.status":"pending","$expr":{"$and":[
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
        "delivery.status":{"$literal":mongodb::bson::serialize_to_bson(&plan.status).map_err(|_| Corrupt)?},
        "delivery.reason":{"$literal":mongodb::bson::serialize_to_bson(&plan.reason).map_err(|_| Corrupt)?},
        "delivery.receipt": if plan.receipt.is_some() {
            Bson::Document(doc! {"$literal":mongodb::bson::serialize_to_bson(&plan.receipt).map_err(|_| Corrupt)?})
        } else { Bson::String("$delivery.receipt".into()) },
        "delivery.lease_until":"$$NOW",
        "delivery.due_at":{"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":plan.delay as i64}}
    }}];
    match plan.effect {
        DeliveryFinishEffect::WriteAttempt => {
            let updated = io
                .collection(OUTBOX)
                .update_one(filter, update)
                .await
                .map_err(Driver)?;
            Ok(projection_matched(updated.matched_count))
        }
        DeliveryFinishEffect::FenceProducer => {
            finish_forbidden(io, namespace, &attempt.destination, filter, update).await
        }
    }
}

// formal: core — Use the original transient and commit retry decisions with one guarded session per attempt. | allocated_project_rules::projection_finish
async fn finish_forbidden<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    destination: &str,
    filter: Document,
    update: Vec<Document>,
) -> Result<bool, ProjectError<T::FenceError>> {
    use ProjectError::{Conflict, Driver};
    for attempt in 0..PROJECTION_ATTEMPTS {
        if let Some(delay) = projection_delay(attempt) {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let mut session = io.client().start_session().await.map_err(Driver)?;
        io.start(&mut session).await.map_err(Driver)?;
        let result = async {
            let updated = io
                .collection(OUTBOX)
                .update_one(filter.clone(), update.clone())
                .session(&mut session)
                .await
                .map_err(Driver)?;
            if !projection_matched(updated.matched_count) {
                return Ok(false);
            }
            allocated_producer::forbid_producer(io, namespace, destination, &mut session).await?;
            Ok(true)
        }
        .await;
        match result {
            Ok(true) => {}
            Ok(false) => {
                io.abort(&mut session).await;
                return Ok(false);
            }
            Err(error) => {
                io.abort(&mut session).await;
                if let Driver(driver) = &error {
                    if io.retry_flags(driver).0 {
                        continue;
                    }
                }
                return Err(error);
            }
        }
        if let Some(result) = projection_finish(io.commit(&mut session).await, true) {
            let finished = result.map_err(Driver)?;
            tracing::error!(
                target: "cma::store::sandbox_usage_export::delivery",
                "usage producer authority refused; delivery is durably stopped"
            );
            return Ok(finished);
        }
    }
    Err(Conflict)
}

// formal: core — Use the existing checked signed sequence and frozen outbox validation. | allocated_stream_records::number
pub async fn event_digest<T: ProjectionTransaction>(
    io: &T,
    stream: &str,
    sequence: u64,
) -> Result<Option<String>, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    let row = io
        .collection(OUTBOX)
        .find_one(doc! {"stream_id":stream,"sequence":number(sequence).map_err(|_| Corrupt)?})
        .await
        .map_err(Driver)?;
    row.map(|row| {
        FrozenUsageEvent::read(&row)
            .map(|event| event.digest)
            .map_err(|_| Corrupt)
    })
    .transpose()
}

// formal: core — Decode the retained BSON and validate its actual header and optional receipt. | allocated_delivery_rules::delivery_state_header
fn state(row: &Document) -> Result<Option<StoredDeliveryState>, ()> {
    let Some(value) = row.get("delivery") else {
        return Ok(None);
    };
    let state: StoredDeliveryState =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| ())?;
    let attempt_version = uuid::Uuid::parse_str(&state.attempt_id)
        .ok()
        .map(|id| id.get_version_num());
    if !delivery_state_header(&DeliveryStateHeader {
        version: state.version,
        destination: &state.destination,
        generation: state.generation,
        status: state.status,
        attempt_version,
        receipt_present: state.receipt.is_some(),
    }) {
        return Err(());
    }
    if let Some(receipt) = &state.receipt {
        receipt
            .validate(&FrozenUsageEvent::read(row).map_err(|_| ())?)
            .map_err(|_| ())?;
    }
    Ok(Some(state))
}
