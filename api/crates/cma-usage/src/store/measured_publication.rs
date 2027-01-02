//! Publish measured usage under the caller's guarded MongoDB transaction.
use crate::{
    allocated_inventory::INVENTORY,
    allocated_project::{ProjectError, ProjectionTransaction, EVIDENCE, OUTBOX},
    allocated_project_rules::{projection_matched, projection_payload_size},
    allocated_stream_records::{decode, encode, hash, number, ResourceSnapshot},
    completeness_contract::Basis,
    completeness_delivery_storage::{measured::MeasuredStatementInput, CompletenessStorage},
    measured_export_keys as keys,
    measured_export_payload::{self as payload, MeasuredEventStream, MeasuredResource},
    measured_export_records::{
        bytes, document, FactHead, MeasuredLease, MeasuredRecordError, MeasuredStream,
    },
    measured_freeze::MeasuredPublication,
    measured_freeze_rules::measured_freeze_identity,
    measured_lease_storage::{self as lease, MeasuredFenceError},
    measured_prepare::MeasuredInput,
    measured_prepare_rules::MeasuredPrepareResource,
    measured_publication_rules::{
        measured_publication_append, measured_publication_completeness,
        measured_publication_opening, measured_publication_plan, measured_publication_positions,
        measured_publication_retention, measured_publication_same_stream, MeasuredAppendError,
        MeasuredCompletenessRoute, MeasuredManifestRecord, MeasuredPublicationHead,
        MeasuredPublicationPositions, MeasuredPublicationStream, MeasuredPublicationWrite,
        MeasuredRetention, MeasuredStoredManifest,
    },
    metric_bindings,
    store::usage_reports::CONTROL,
};
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    ClientSession,
};
use serde_json::{json, Value};

pub enum MeasuredPublicationError<E> {
    Driver(MongoError),
    Completeness(ProjectError<E>),
    Record(MeasuredRecordError),
    AllocatedRecord,
    Corrupt,
    Conflict,
}

pub struct MeasuredPublicationContext<'a, E> {
    pub namespace: &'a str,
    pub completeness_enabled: bool,
    pub corrupt: fn() -> E,
}

type Publication = MeasuredPublication<MeasuredInput>;
type RetainedHead = FactHead<ResourceSnapshot>;

// formal: core — Encode the exact leased stream and apply its original MongoDB fence. | measured_lease_rules::measured_lease_fenced
pub(super) async fn fence_measured_in<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    lease: &MeasuredLease,
) -> Result<(), MeasuredPublicationError<T::FenceError>> {
    use MeasuredPublicationError::{AllocatedRecord, Conflict, Driver};
    let record = encode(&lease.stream).map_err(|_| AllocatedRecord)?;
    lease::fence_measured(&io.collection(INVENTORY), session, lease, record)
        .await
        .map_err(|error| match error {
            MeasuredFenceError::Driver(error) => Driver(error),
            MeasuredFenceError::Conflict => Conflict,
        })
}

// formal: core — Fence the exact leased input and each retained binding on the caller's MongoDB session. | measured_publication_rules::measured_publication_same_stream
pub async fn publish_measured_in<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    lease: &MeasuredLease,
    publication: &Publication,
    context: MeasuredPublicationContext<'_, T::FenceError>,
) -> Result<bool, MeasuredPublicationError<T::FenceError>> {
    use MeasuredPublicationError::{AllocatedRecord, Conflict, Corrupt, Driver};
    let input = &publication.manifest.input;
    if !measured_publication_same_stream(
        &stream_fields(&input.stream),
        &stream_fields(&lease.stream),
    ) {
        return Err(Corrupt);
    }
    fence_measured_in(io, session, lease).await?;
    let matched = io
        .collection(CONTROL)
        .update_one(
            doc! {"_id":"observer","revision":input.mapping_revision},
            doc! {"$inc":{"control_write_fence":1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .matched_count;
    if !projection_matched(matched) {
        return Err(Conflict);
    }
    for binding in &input.bindings {
        let revision = number(binding.revision).map_err(|_| AllocatedRecord)?;
        let record = encode(binding).map_err(|_| AllocatedRecord)?;
        let matched = io
            .collection(metric_bindings::COLLECTION)
            .update_one(
                doc! {"_id": &binding.id, "revision": revision, "record": record},
                doc! {"$inc": {"measured_write_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .matched_count;
        if !projection_matched(matched) {
            return Err(Conflict);
        }
    }
    publish_fenced(
        io,
        session,
        lease,
        publication,
        "late_sample",
        true,
        context,
    )
    .await
}

// formal: core — Apply the verified predecessor and manifest plan in the original MongoDB write order. | measured_publication_rules::measured_publication_plan
pub async fn publish_fenced<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    lease: &MeasuredLease,
    publication: &Publication,
    reason: &str,
    advance: bool,
    context: MeasuredPublicationContext<'_, T::FenceError>,
) -> Result<bool, MeasuredPublicationError<T::FenceError>> {
    use MeasuredPublicationError::{
        AllocatedRecord, Completeness, Conflict, Corrupt, Driver, Record,
    };
    let input = &publication.manifest.input;
    let mut stream = lease.stream.clone();
    let key = keys::head(&stream.id, input.minute);
    let actual: Option<RetainedHead> = io
        .collection(INVENTORY)
        .find_one(doc! {"_id":keys::id(&key)})
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .as_ref()
        .map(decode)
        .transpose()
        .map_err(|_| AllocatedRecord)?;
    let plan = measured_publication_plan(
        actual.as_ref().map(head_fields),
        input.predecessor.as_ref().map(head_fields),
        publication.result_digest.as_deref(),
        publication.manifest.hold.as_deref(),
        advance,
    )
    .ok_or(Conflict)?;
    let held = plan.write == MeasuredPublicationWrite::Hold;
    let writes_fact = plan.write == MeasuredPublicationWrite::Fact;
    if plan.retain_manifest {
        retain_manifest(io, session, publication).await?;
    }
    if held {
        let key = keys::hold(&stream.id, input.minute);
        io.collection(INVENTORY).replace_one(doc! {"_id":keys::id(&key)}, doc! {
            "_id":keys::id(&key),"document_schema_version":1_i64,"stream_id":&stream.id,
            "minute":number(input.minute).map_err(|_| AllocatedRecord)?,"evidence_id":&publication.digest,"reason":&publication.manifest.hold,
        }).upsert(true).session(&mut *session).await.map_err(Driver)?;
    } else if writes_fact {
        if measured_publication_opening(plan.write, stream.sequence) {
            let event = payload::open(
                payload::event(
                    event_stream(&stream),
                    input.minute,
                    &publication.opening_id,
                    &publication.digest,
                    lease.now,
                )
                .ok_or(Corrupt)?,
                stream.tracking_started_at,
                stream.capture_start,
            );
            append_measured(io, session, &mut stream, &publication.digest, -1, &event).await?;
        }
        let revision = measured_freeze_identity(
            actual
                .as_ref()
                .map(|head| (head.fact_id.as_str(), head.revision)),
        )
        .ok_or(Corrupt)?
        .revision;
        let fact = payload::fact(
            publication.manifest.frozen.as_ref().ok_or(Corrupt)?.fact(),
            MeasuredResource {
                runtime_id: input.resource.runtime_id.as_deref(),
                runtime_generation: input.resource.runtime_generation,
                home_id: input.resource.home_id.as_deref(),
                home_generation: input.resource.home_generation.as_deref(),
            },
            &publication.fact_id,
            revision,
        );
        let mut event = payload::event(
            event_stream(&stream),
            input.minute,
            &publication.event_id,
            &publication.digest,
            lease.now,
        )
        .ok_or(Corrupt)?;
        if let Some(head) = &actual {
            event["kind"] = "correction".into();
            event["correction"] = json!({"fact_id":head.fact_id,"expected_predecessor_event_id":head.event_id,
                "expected_predecessor_digest":head.digest,"expected_evidence_revision":head.revision.to_string(),"replacement":fact,"reason":reason});
        } else {
            event["kind"] = "usage".into();
            event["facts"] = json!([fact]);
        }
        append_measured(io, session, &mut stream, &publication.digest, 0, &event).await?;
        let head = FactHead {
            fact_id: publication.fact_id.clone(),
            revision,
            event_id: publication.event_id.clone(),
            digest: stream.previous_digest.clone().ok_or(Corrupt)?,
            evidence_id: publication.digest.clone(),
            input_digest: publication.result_digest.clone().ok_or(Corrupt)?,
            resource: input.resource.clone(),
        };
        io.collection(INVENTORY)
            .replace_one(
                doc! {"_id":keys::id(&key)},
                document(&key, &head).map_err(Record)?,
            )
            .upsert(actual.is_none())
            .session(&mut *session)
            .await
            .map_err(Driver)?;
    }
    let completeness = CompletenessStorage::new(io, context.namespace);
    if plan.stage_hold {
        completeness
            .stage_measured_hold(
                session,
                &stream,
                input.minute,
                input.mapping_revision,
                publication.manifest.hold.as_deref(),
                context.corrupt,
            )
            .await
            .map_err(Completeness)?;
    }
    // The local flag controls the first statement. Once a minute has a
    // chain, every writer must carry its holds and corrections forward.
    let stage = match measured_publication_completeness(plan.write, context.completeness_enabled) {
        MeasuredCompletenessRoute::Skip => false,
        MeasuredCompletenessRoute::Stage => true,
        MeasuredCompletenessRoute::ReadRetained => completeness
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Measured,
            )
            .await
            .map_err(Completeness)?
            .is_some(),
    };
    if stage {
        let current: RetainedHead = io
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&key)})
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .as_ref()
            .map(decode)
            .transpose()
            .map_err(|_| AllocatedRecord)?
            .ok_or(Corrupt)?;
        let statement_input = MeasuredStatementInput {
            minute: input.minute,
            mapping_revision: input.mapping_revision,
            captures: &input.captures,
            bindings: &input.bindings,
            resource: &input.resource,
            frozen: publication.manifest.frozen.as_ref(),
        };
        let outcome = completeness
            .stage_measured_completeness(
                session,
                &stream,
                &statement_input,
                &current,
                &|| input.bindings(),
                context.corrupt,
            )
            .await
            .map_err(Completeness)?;
        completeness
            .record_measured_completeness(session, &stream, input.minute, &current, outcome)
            .await
            .map_err(Completeness)?;
    }
    if !held {
        io.collection(INVENTORY)
            .delete_one(doc! {"_id":keys::id(&keys::hold(&stream.id,input.minute))})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
    }
    let positions = measured_publication_positions(
        MeasuredPublicationPositions {
            next: stream.next_minute,
            replay: stream.replay_minute,
            replay_turn: stream.replay_turn,
        },
        input.minute,
        stream.capture_start,
        lease.now,
        input.replay,
        advance,
    );
    stream.next_minute = positions.next;
    stream.replay_minute = positions.replay;
    stream.replay_turn = positions.replay_turn;
    let changed = io
        .collection(INVENTORY)
        .update_one(
            lease::active_filter(lease),
            doc! {"$set":{"record":encode(&stream).map_err(|_| AllocatedRecord)?}},
        )
        .session(session)
        .await
        .map_err(Driver)?;
    if !projection_matched(changed.matched_count) {
        return Err(Conflict);
    }
    Ok(writes_fact)
}

// formal: core — Project the complete BSON row and use the verified insert, retain, or refuse outcome. | measured_publication_rules::measured_publication_retention
async fn retain_manifest<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    publication: &Publication,
) -> Result<(), MeasuredPublicationError<T::FenceError>> {
    use MeasuredPublicationError::{Corrupt, Driver};
    let stream = &publication.manifest.input.stream;
    let id = format!("measured:{}:{}", stream.id, publication.digest);
    let old = io
        .collection(EVIDENCE)
        .find_one(doc! {"_id":&id})
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let expected = MeasuredManifestRecord {
        id: &id,
        stream: &stream.id,
        owner: &stream.owner,
        sandbox: &stream.sandbox_id,
        digest: &publication.digest,
        bytes: &publication.bytes,
    };
    match manifest_retention(old.as_ref(), &expected) {
        MeasuredRetention::Insert => {
            let document = doc! {"_id":&id,"document_schema_version":1_i64,"stream_id":&stream.id,"owner":&stream.owner,
            "sandbox_id":&stream.sandbox_id,"source_id":&publication.digest,"part":0_i64,
            "source_digest":&publication.digest,"manifest":bytes(publication.bytes.clone())};
            io.collection(EVIDENCE)
                .insert_one(document)
                .session(session)
                .await
                .map_err(Driver)?;
        }
        MeasuredRetention::Retain => {}
        MeasuredRetention::Refuse => return Err(Corrupt),
    }
    Ok(())
}

// formal: core — Project exact BSON tags and generic binary bytes before deciding custody. | measured_publication_rules::measured_publication_retention
fn manifest_retention(
    old: Option<&Document>,
    expected: &MeasuredManifestRecord<'_>,
) -> MeasuredRetention {
    let old = old.map(|document| MeasuredStoredManifest {
        fields: document.len(),
        id: document.get_str("_id").ok(),
        version: document.get_i64("document_schema_version").ok(),
        stream: document.get_str("stream_id").ok(),
        owner: document.get_str("owner").ok(),
        sandbox: document.get_str("sandbox_id").ok(),
        source: document.get_str("source_id").ok(),
        part: document.get_i64("part").ok(),
        digest: document.get_str("source_digest").ok(),
        bytes: document
            .get_binary_generic("manifest")
            .ok()
            .map(Vec::as_slice),
    });
    measured_publication_retention(old.as_ref(), expected)
}

// formal: core — Bind the exact event ID and signed next sequence before inserting the original canonical JSON bytes. | measured_publication_rules::measured_publication_append
async fn append_measured<T: ProjectionTransaction>(
    io: &T,
    session: &mut ClientSession,
    stream: &mut MeasuredStream,
    source_id: &str,
    part: i64,
    event: &Value,
) -> Result<(), MeasuredPublicationError<T::FenceError>> {
    use MeasuredPublicationError::{AllocatedRecord, Corrupt, Driver};
    let payload = serde_json_canonicalizer::to_vec(event).map_err(|_| Corrupt)?;
    if !projection_payload_size(payload.len()) {
        return Err(Corrupt);
    }
    let digest = hash(&payload);
    let (event_id, sequence) =
        measured_publication_append(stream.sequence, event["event_id"].as_str()).map_err(
            |error| match error {
                MeasuredAppendError::EventId => Corrupt,
                MeasuredAppendError::Sequence => AllocatedRecord,
            },
        )?;
    io.collection(OUTBOX).insert_one(doc! {"_id":event_id,
        "document_schema_version":1_i64,"stream_id":&stream.id,"owner":&stream.owner,"sandbox_id":&stream.sandbox_id,
        "sequence":sequence,"source_id":source_id,"part":part,"digest":&digest,"payload":bytes(payload),
        "charge_disposition":"nonbillable_shadow"}).session(session).await.map_err(Driver)?;
    stream.sequence = sequence as u64;
    stream.previous_digest = Some(digest);
    Ok(())
}

// formal: no decision — Borrow every stored predecessor field before publication.
fn head_fields(head: &RetainedHead) -> MeasuredPublicationHead<'_> {
    MeasuredPublicationHead {
        fact_id: &head.fact_id,
        revision: head.revision,
        event_id: &head.event_id,
        digest: &head.digest,
        evidence_id: &head.evidence_id,
        input_digest: &head.input_digest,
        resource: MeasuredPrepareResource {
            runtime_id: head.resource.runtime_id.as_deref(),
            runtime_generation: head.resource.runtime_generation,
            home_id: head.resource.home_id.as_deref(),
            home_generation: head.resource.home_generation.as_deref(),
        },
    }
}

// formal: no decision — Borrow the exact retained stream record for the lease comparison.
fn stream_fields(stream: &MeasuredStream) -> MeasuredPublicationStream<'_> {
    MeasuredPublicationStream {
        id: &stream.id,
        source: &stream.source_stream,
        epoch: &stream.source_epoch,
        namespace: &stream.namespace,
        owner: &stream.owner,
        issuer: &stream.owner_issuer,
        sandbox: &stream.sandbox_id,
        capture: stream.capture_start,
        tracking: stream.tracking_started_at,
        next: stream.next_minute,
        replay: stream.replay_minute,
        replay_turn: stream.replay_turn,
        sequence: stream.sequence,
        previous: stream.previous_digest.as_deref(),
    }
}

// formal: no decision — Borrow the existing event scope and stream coordinates.
fn event_stream(stream: &MeasuredStream) -> MeasuredEventStream<'_> {
    MeasuredEventStream {
        namespace: &stream.namespace,
        id: &stream.id,
        sequence: stream.sequence,
        previous_digest: stream.previous_digest.as_deref(),
        owner_issuer: &stream.owner_issuer,
        owner: &stream.owner,
        sandbox_id: &stream.sandbox_id,
        source_epoch: &stream.source_epoch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{spec::BinarySubtype, Binary};

    #[test]
    fn manifest_projection_matches_bson_document_equality() {
        let expected = MeasuredManifestRecord {
            id: "measured:stream:digest",
            stream: "stream",
            owner: "owner",
            sandbox: "sandbox",
            digest: "digest",
            bytes: b"frozen",
        };
        let canonical = doc! {"_id":expected.id,"document_schema_version":1_i64,
        "stream_id":expected.stream,"owner":expected.owner,"sandbox_id":expected.sandbox,
        "source_id":expected.digest,"part":0_i64,"source_digest":expected.digest,
        "manifest":bytes(expected.bytes.to_vec())};
        let mut reordered = canonical.clone();
        reordered.remove("owner");
        reordered.insert("owner", expected.owner);
        let mut wrong_type = canonical.clone();
        wrong_type.insert("document_schema_version", 1_i32);
        let mut wrong_subtype = canonical.clone();
        wrong_subtype.insert(
            "manifest",
            Binary {
                subtype: BinarySubtype::BinaryOld,
                bytes: expected.bytes.to_vec(),
            },
        );
        let mut extra = canonical.clone();
        extra.insert("extra", "field");
        let mut wrong_bytes = canonical.clone();
        wrong_bytes.insert("manifest", bytes(b"frozeN".to_vec()));
        assert_eq!(
            manifest_retention(None, &expected),
            MeasuredRetention::Insert
        );
        for old in [
            canonical.clone(),
            reordered,
            wrong_type,
            wrong_subtype,
            extra,
            wrong_bytes,
        ] {
            assert_eq!(
                manifest_retention(Some(&old), &expected) == MeasuredRetention::Retain,
                old == canonical
            );
        }
    }
}
