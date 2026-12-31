//! Same-session projection of retained source rows into evidence and allocated events.

use crate::{
    allocated_payload::{self, AllocatedPayloadError, Ids},
    allocated_payload_rules::{payload_sequence, PayloadResourceFields},
    allocated_project_rules::{
        capture_identity, capture_is_pending, projection_admission, projection_body_retry,
        projection_cursor, projection_delay, projection_evidence_count, projection_finish,
        projection_matched, projection_part, projection_payload_size, projection_writes,
        CaptureIdentity, ProjectionAdmission, ProjectionCoordinates, ProjectionSource,
        ProjectionWrite, StoredCaptureIdentity,
    },
    allocated_stream_records::{
        decode, encode, hash, number, Captured, InvalidAllocatedRecord, Stream,
    },
    sandbox_usage::UsageTotals,
    sandbox_usage_evidence::{project, MinuteFact, MAX_FACTS},
    usage_outbox_rules::same_outbox_text,
};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Document},
    error::Error as MongoError,
    Client, ClientSession, Collection,
};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

pub const CAPTURES: &str = "sandbox_usage_captures_v1";
pub const EVIDENCE: &str = "sandbox_usage_evidence_v1";
pub const OUTBOX: &str = "sandbox_usage_outbox_v1";
pub const STREAMS: &str = "sandbox_usage_streams_v1";

#[derive(Debug)]
pub enum ProjectError<E> {
    Corrupt,
    BindingMissing,
    Conflict,
    Driver(MongoError),
    Fence(E),
}

pub use crate::allocated_project_rules::ProjectCommit;

pub const PROJECTION_ATTEMPTS: usize = 5;

#[async_trait::async_trait]
pub trait ProjectionTransaction: Sync {
    type FenceError: Send;

    fn client(&self) -> &Client;
    fn collection(&self, name: &str) -> Collection<Document>;
    fn retry_flags(&self, error: &MongoError) -> (bool, bool);
    async fn start(&self, session: &mut ClientSession) -> Result<(), MongoError>;
    async fn abort(&self, session: &mut ClientSession);
    async fn commit(&self, session: &mut ClientSession) -> ProjectCommit<MongoError>;
    async fn fence(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
    ) -> Result<(), ProjectError<Self::FenceError>>;
}

// formal: core — Use the original MongoDB session hooks and the actual driver retry classifications. | allocated_project_rules::projection_body_retry
pub async fn project_one<T: ProjectionTransaction>(
    io: &T,
    id: &str,
    now: u64,
) -> Result<bool, ProjectError<T::FenceError>> {
    use ProjectError::{Conflict, Driver};

    for attempt in 0..PROJECTION_ATTEMPTS {
        if let Some(delay) = projection_delay(attempt) {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let mut session = io.client().start_session().await.map_err(Driver)?;
        io.start(&mut session).await.map_err(Driver)?;
        let projected = match project_in(io, &mut session, id, now).await {
            Ok(projected) => projected,
            Err(error) => {
                io.abort(&mut session).await;
                if let Driver(error) = &error {
                    let (transient, duplicate) = io.retry_flags(error);
                    if projection_body_retry(transient, duplicate) {
                        continue;
                    }
                }
                return Err(error);
            }
        };
        if let Some(result) = projection_finish(io.commit(&mut session).await, projected) {
            return result.map_err(Driver);
        }
    }
    Err(Conflict)
}

// formal: core — MongoDB supplies the capture and stream records, and the admitted batch follows the proved write plan. | allocated_project_rules::projection_writes
async fn project_in<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    id: &str,
    now: u64,
) -> Result<bool, ProjectError<T::FenceError>> {
    use ProjectError::{BindingMissing, Conflict, Corrupt, Driver};

    let Some(document) = io
        .collection(CAPTURES)
        .find_one(doc! {"_id":id})
        .session(&mut *session)
        .await
        .map_err(Driver)?
    else {
        return Ok(false);
    };
    let capture = read_capture(&document).map_err(|_| Corrupt)?;
    if !capture_is_pending(document.get_bool("complete").ok()).ok_or(Corrupt)? {
        return Ok(false);
    }
    let mut stream = Stream::read(
        &io.collection(STREAMS)
            .find_one(doc! {"_id":&capture.stream_id})
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .ok_or(Corrupt)?,
    )
    .map_err(|_| Corrupt)?;
    let source = &capture.source;
    let resource = &capture.resource;
    match projection_admission(
        &ProjectionCoordinates {
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
            first: stream.first_revision,
            last: stream.last_revision,
            projected: stream.projected_revision,
        },
        &ProjectionSource {
            owner: source.owner.as_str(),
            sandbox: source.sandbox_id.as_str(),
            revision: source.revision,
            previous: capture.previous_revision,
            started: source.started_at,
            ended: source.ended_at,
            source_gap: capture.source_gap,
            running: source.allocation.running,
            disk_gib: source.allocation.disk_gib,
            bindings: PayloadResourceFields {
                runtime_id: resource.runtime_id.as_deref(),
                runtime_generation: resource.runtime_generation,
                home_id: resource.home_id.as_deref(),
                home_generation: resource.home_generation.as_deref(),
            },
        },
    ) {
        ProjectionAdmission::Corrupt => return Err(Corrupt),
        ProjectionAdmission::Wait => return Ok(false),
        ProjectionAdmission::Hold(reason) => {
            io.collection(CAPTURES)
                .update_one(
                    doc! {"_id":id,"complete":false},
                    doc! {"$set":{"projection_hold":reason}},
                )
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            return Ok(false);
        }
        ProjectionAdmission::Project => {}
    }
    let cursor = projection_cursor(document.get_i64("next_second").ok()).ok_or(Corrupt)?;
    let batch = project(source, cursor).map_err(|_| Corrupt)?;
    let part = projection_part(source.started_at, cursor, MAX_FACTS as u64).ok_or(Corrupt)?;
    let ids = Ids::for_window(&stream, &capture, part, &batch.facts);
    let plan = projection_writes(
        stream.sequence,
        cursor,
        batch.next_second,
        batch.complete,
        source.revision,
        stream.projected_revision,
    );
    let payload_error = |error| match error {
        AllocatedPayloadError::Corrupt => Corrupt,
        AllocatedPayloadError::BindingMissing => BindingMissing,
    };
    if let Some(opening_part) = plan.opening_part {
        let event = allocated_payload::opening(&stream, &capture, &ids.opening, now)
            .map_err(payload_error)?;
        append(io, session, &mut stream, &capture, opening_part, &event).await?;
    }
    let event = allocated_payload::usage(&stream, &capture, &batch.facts, &ids, part, now)
        .map_err(payload_error)?;
    for write in plan.steps {
        match write {
            ProjectionWrite::Evidence => {
                if let Some(count) = projection_evidence_count(batch.facts.len(), ids.facts.len()) {
                    let mut facts = Vec::with_capacity(count);
                    for index in 0..count {
                        facts.push(
                            evidence_document(
                                &stream,
                                &document,
                                id,
                                &batch.facts[index],
                                &ids.facts[index],
                            )
                            .map_err(|_| Corrupt)?,
                        );
                    }
                    io.collection(EVIDENCE)
                        .insert_many(facts)
                        .session(&mut *session)
                        .await
                        .map_err(Driver)?;
                }
            }
            ProjectionWrite::UsageOutbox => {
                append(
                    io,
                    session,
                    &mut stream,
                    &capture,
                    number(part).map_err(|_| Corrupt)?,
                    &event,
                )
                .await?;
                stream.projected_revision = plan.projected_revision;
            }
            ProjectionWrite::CaptureCursor => {
                let changed = io.collection(CAPTURES).update_one(
                    doc! {"_id":id,"next_second":number(plan.expected_cursor).map_err(|_| Corrupt)?,"complete":false},
                    doc! {"$set":{"next_second":number(plan.next_cursor).map_err(|_| Corrupt)?,"complete":plan.complete}},
                ).session(&mut *session).await.map_err(Driver)?;
                if !projection_matched(changed.matched_count) {
                    return Err(Conflict);
                }
            }
            ProjectionWrite::Stream => {
                let changed = io
                    .collection(STREAMS)
                    .replace_one(
                        doc! {"_id":&stream.id},
                        stream.document().map_err(|_| Corrupt)?,
                    )
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                if !projection_matched(changed.matched_count) {
                    return Err(Conflict);
                }
            }
            ProjectionWrite::CompletenessFence => io.fence(session, &stream).await?,
        }
    }
    Ok(true)
}

#[derive(Serialize)]
#[serde(rename = "MinuteFact")]
struct EvidenceFact<'a> {
    part: u64,
    bucket_start: u64,
    started_at: u64,
    ended_at: u64,
    quantity: &'a UsageTotals,
    retained_home_seconds: u64,
}

// formal: core — Project the original fact fields into the BSON codec and check the signed part. | report_view_finish_rules::signed_count
fn evidence_document(
    stream: &Stream,
    capture: &Document,
    source_id: &str,
    fact: &MinuteFact,
    fact_id: &str,
) -> Result<Document, InvalidAllocatedRecord> {
    Ok(doc! {
        "_id":fact_id,"document_schema_version":1_i64,"stream_id":&stream.id,
        "owner":&stream.owner,"sandbox_id":&stream.sandbox_id,"source_id":source_id,
        "part":number(fact.part)?,
        "record":encode(&EvidenceFact {
            part: fact.part, bucket_start: fact.bucket_start, started_at: fact.started_at,
            ended_at: fact.ended_at, quantity: &fact.quantity,
            retained_home_seconds: fact.retained_home_seconds,
        }).map_err(|_| InvalidAllocatedRecord)?,
        "source_digest":capture.get_str("source_digest").map_err(|_| InvalidAllocatedRecord)?,
    })
}

// formal: core — Canonical JSON and MongoDB provide the bytes and the write. Apply the exact byte and sequence limits. | allocated_project_rules::projection_payload_size
async fn append<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    stream: &mut Stream,
    capture: &Captured,
    part: i64,
    event: &Value,
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    let bytes = serde_json_canonicalizer::to_vec(event).map_err(|_| Corrupt)?;
    if !projection_payload_size(bytes.len()) {
        return Err(Corrupt);
    }
    let digest = hash(&bytes);
    stream.sequence = payload_sequence(stream.sequence, 0, 0).ok_or(Corrupt)?;
    io.collection(OUTBOX)
        .insert_one(doc! {
            "_id":event["event_id"].as_str().ok_or(Corrupt)?,
            "document_schema_version":1_i64,"stream_id":&stream.id,
            "owner":&stream.owner,"sandbox_id":&stream.sandbox_id,
            "sequence":number(stream.sequence).map_err(|_| Corrupt)?,
            "source_id":capture.source.transaction_id(),"part":part,
            "digest":&digest,"payload":Binary { subtype: BinarySubtype::Generic, bytes },
            "charge_disposition":"nonbillable_shadow",
        })
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    stream.previous_digest = Some(digest);
    Ok(())
}

// formal: core — The BSON and JSON codecs supply the stored and recomputed identities and digest. | allocated_project_rules::capture_identity
pub fn read_capture(document: &Document) -> Result<Captured, InvalidAllocatedRecord> {
    let capture: Captured = decode(document)?;
    let event = &capture.source;
    if !capture_identity(
        &StoredCaptureIdentity {
            transaction: document.get_str("_id").ok(),
            sandbox: document.get_str("sandbox_id").ok(),
            owner: document.get_str("owner").ok(),
            stream: document.get_str("stream_id").ok(),
            revision: document.get_i64("revision").ok(),
        },
        &CaptureIdentity {
            transaction: &event.transaction_id(),
            sandbox: event.sandbox_id.as_str(),
            owner: event.owner.as_str(),
            stream: &capture.stream_id,
            revision: event.revision,
        },
    ) {
        return Err(InvalidAllocatedRecord);
    }
    let digest = hash(&serde_json::to_vec(&capture).map_err(|_| InvalidAllocatedRecord)?);
    if !same_outbox_text(document.get_str("source_digest").ok(), Some(&digest)) {
        return Err(InvalidAllocatedRecord);
    }
    Ok(capture)
}
