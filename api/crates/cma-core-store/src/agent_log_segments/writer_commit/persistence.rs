//! Apply one validated publication plan in the caller's transaction. Any error
//! requires aborting the whole transaction, including the caller's domain writes.
use super::{
    fields::{
        agent_guard, field_base, field_term, log_envelope, queues_writes, reserved_field,
        supplied_field_agrees, write_failure, CapturedAgent, FieldPlace, FieldTerm, LogEnvelope,
        WriteFailure,
    },
    rules::stored_exactly,
    *,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reader_rules::gate_write_matched,
    agent_log_segments::{
        capture::rules::database_matches, corrupt, log_store::agent_database, EVIDENCE, HEADS,
        PROJECTIONS, PUBLICATIONS, SEGMENTS,
    },
    agent_log_storage::{ACTIVE_PROOFS, INTEGRITY_FIELD},
    sandbox_storage::agent_records::agent_replacement_fields,
};
use cma_kit_mongo::transactions::is_duplicate_key;
use mongodb::{
    bson::{self, doc, Bson},
    error::UNKNOWN_TRANSACTION_COMMIT_RESULT,
};

// formal: core — Write one publication to the captured rows only. | BSON and MongoDB driver | Consume the permit, update the Agent and write rows, seal, head, projection, proof, evidence and receipt in this order on the caller's transaction. | agent_log_reader_rules::gate_write_matched
pub(super) async fn persist<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    prepared: PreparedPublication<TransactionIdentity>,
    aggregate: AggregateUpdate,
) -> Result<Publication, TransactionLogError> {
    scope.require(&prepared.transaction)?;
    if !database_matches(&prepared.database, &store.agents.namespace().db) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let (filter, update) = aggregate_update(&prepared, aggregate)?;
    let session = scope.session();
    let database = agent_database(store);
    let segments = store.segments;
    if let Some(permit) = &prepared.permit {
        permit
            .consume(
                &database,
                prepared.admission.as_ref().ok_or_else(corrupt)?,
                session,
            )
            .await?;
    }
    let written = store
        .agents
        .update_one(filter, update)
        .session(&mut *session)
        .await
        .map_err(classify)?;
    require_one(written.matched_count)?;

    // Exact original buffers used for planning are inserted unchanged. There is
    // one global sequence interval and no independently durable successor/seal.
    if !prepared.batch.rows().is_empty() {
        store
            .agent_log
            .clone_with_type::<RawDocumentBuf>()
            .insert_many(prepared.batch.rows())
            .session(&mut *session)
            .await
            .map_err(classify)?;
    }
    if let Some(seal) = &prepared.plan.seal {
        segments
            .seals
            .insert_one(bson::serialize_to_document(seal).map_err(|_| corrupt())?)
            .session(&mut *session)
            .await
            .map_err(classify)?;
    }
    let head = bson::serialize_to_document(&prepared.plan.head).map_err(|_| corrupt())?;
    match prepared.source {
        SourceFormat::Legacy => {
            segments
                .heads
                .insert_one(head)
                .session(&mut *session)
                .await
                .map_err(classify)?;
            segments
                .projections
                .insert_one(prepared.delta.projection)
                .session(&mut *session)
                .await
                .map_err(classify)?;
        }
        SourceFormat::Segmented => {
            let replaced = segments
                .heads
                .replace_one(
                    bson::serialize_to_document(&prepared.before).map_err(|_| corrupt())?,
                    head,
                )
                .session(&mut *session)
                .await
                .map_err(classify)?;
            require_one(replaced.matched_count)?;
            let filter = projection_filter(&prepared.before, &prepared.delta);
            let replaced = segments
                .projections
                .replace_one(filter, prepared.delta.projection)
                .session(&mut *session)
                .await
                .map_err(classify)?;
            require_one(replaced.matched_count)?;
        }
    }
    if let Some(proof) = prepared.active_proof {
        proof.persist(&database, session).await?;
    }
    for write in prepared.evidence {
        if let Some(before) = write.before {
            let replaced = segments
                .evidence
                .replace_one(before, write.after)
                .session(&mut *session)
                .await
                .map_err(classify)?;
            require_one(replaced.matched_count)?;
        } else {
            segments
                .evidence
                .insert_one(write.after)
                .session(&mut *session)
                .await
                .map_err(classify)?;
        }
    }
    segments
        .publications
        .insert_one(bson::serialize_to_document(&prepared.receipt).map_err(|_| corrupt())?)
        .session(session)
        .await
        .map_err(classify)?;
    Ok(prepared.receipt)
}

/// Queue every write of a validated segmented publication onto the caller's
/// ordered multi-collection batch, preserving exact CAS filters and raw BSON log bytes.
// formal: core — Queue the same writes in the same order only without a preparation permit. | BSON and the caller's batch | Bind the plan to its transaction and database, then queue each write once. | agent_log_segments::writer_commit::fields::queues_writes
pub(super) fn plan_persist_writes<A: Sync, P: ReadPort, B>(
    store: AgentLogs<'_, A, P>,
    scope: &impl CaptureScope<Identity = TransactionIdentity>,
    prepared: PreparedPublication<TransactionIdentity>,
    aggregate: AggregateUpdate,
    writes: QueuedWrites<'_, B>,
) -> Result<Publication, TransactionLogError> {
    scope.require(&prepared.transaction)?;
    let db = store.agents.namespace().db;
    if !database_matches(&prepared.database, &db) || !queues_writes(prepared.permit.as_ref()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let QueuedWrites {
        batch,
        insert_row,
        insert,
        update,
        replace,
        put_proof,
    } = writes;
    let rows = |name: &str| Namespace::new(&db, name);
    let (filter, fields) = aggregate_update(&prepared, aggregate)?;
    update(batch, store.agents.namespace(), filter, fields);
    for row in prepared.batch.rows() {
        insert_row(batch, store.agent_log.namespace(), row)?;
    }
    if let Some(seal) = &prepared.plan.seal {
        insert(
            batch,
            rows(SEGMENTS),
            bson::serialize_to_document(seal).map_err(|_| corrupt())?,
        );
    }
    let head = bson::serialize_to_document(&prepared.plan.head).map_err(|_| corrupt())?;
    match prepared.source {
        SourceFormat::Legacy => {
            insert(batch, rows(HEADS), head);
            insert(batch, rows(PROJECTIONS), prepared.delta.projection);
        }
        SourceFormat::Segmented => {
            replace(
                batch,
                rows(HEADS),
                bson::serialize_to_document(&prepared.before).map_err(|_| corrupt())?,
                head,
            );
            let filter = projection_filter(&prepared.before, &prepared.delta);
            replace(batch, rows(PROJECTIONS), filter, prepared.delta.projection);
        }
    }
    if let Some(proof) = prepared.active_proof {
        let (filter, document) = proof.write_spec()?;
        put_proof(batch, rows(ACTIVE_PROOFS), filter, document);
    }
    for write in prepared.evidence {
        if let Some(before) = write.before {
            replace(batch, rows(EVIDENCE), before, write.after);
        } else {
            insert(batch, rows(EVIDENCE), write.after);
        }
    }
    insert(
        batch,
        rows(PUBLICATIONS),
        bson::serialize_to_document(&prepared.receipt).map_err(|_| corrupt())?,
    );
    Ok(prepared.receipt)
}

// formal: no decision — Name the exact projection row that the plan was made from.
fn projection_filter(before: &Head, delta: &ProjectionDelta) -> Document {
    doc! {
        "_id": &before.agent_id,
        "format_version": before.projection_format,
        "incarnation": &before.incarnation,
        "evidence_generation": &before.evidence_generation,
        "through_seq": delta.expected_through,
        "head_revision": delta.expected_revision,
    }
}

// formal: core — Accept a guarded write only when it matched one row. | MongoDB driver | Read the acknowledged match count. | agent_log_reader_rules::gate_write_matched
fn require_one(matched: u64) -> Result<(), SandboxStoreError> {
    if !gate_write_matched(matched) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: core — Refuse a caller's update that differs from the next Agent or names a log field. | BSON | Compare every stored Agent field and look at every supplied field name. | agent_log_segments::writer_commit::fields::reserved_field
fn require_fields(
    fields: &Document,
    canonical: &Document,
    last: &Bson,
) -> Result<(), SandboxStoreError> {
    // The caller provides its full existing Agent replacement fields. Require
    // exact agreement with the planned result, including derived query fields.
    // Extra caller-owned checkpoint/domain fields remain in the same update.
    for (field, expected) in canonical {
        if !stored_exactly(fields.get(field), expected, <Bson as PartialEq>::eq) {
            return Err(corrupt());
        }
    }
    for name in fields.keys() {
        if reserved_field(name, canonical.get(&name[..field_base(name)])) {
            return Err(corrupt());
        }
    }
    if !supplied_field_agrees(fields.get("last_seq"), last, <Bson as PartialEq>::eq) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Bind the one Agent write to the captured row and set the next log fields with it. | BSON | Encode the planned guard and fields in the original order beside the caller's own predicate. | agent_log_segments::writer_commit::fields::agent_guard
fn aggregate_update<I>(
    prepared: &PreparedPublication<I>,
    aggregate: AggregateUpdate,
) -> Result<(Document, Document), SandboxStoreError> {
    let current = &prepared.current;
    let next = &prepared.next;
    let mut fields = aggregate.fields;
    let canonical = agent_replacement_fields(next)?;
    let last = i64::try_from(next.conversation.last_seq).map_err(|_| corrupt())?;
    require_fields(&fields, &canonical, &Bson::Int64(last))?;
    let head = &prepared.plan.head;
    fields.insert("last_seq", last);
    let after = log_envelope(SourceFormat::Segmented, &head.incarnation, head.revision);
    fields.extend(envelope_fields(&after, FieldPlace::NextRow));
    let before = log_envelope(
        prepared.source,
        &prepared.before.incarnation,
        prepared.before.revision,
    );
    let source_format = envelope_fields(&before, FieldPlace::Guard);
    let guard = agent_guard(CapturedAgent {
        id: current.id.as_str(),
        revision: i64::try_from(current.revision).map_err(|_| corrupt())?,
        last: prepared.before.last_seq,
        generation: current
            .conversation
            .runtime_generation
            .map(i64::try_from)
            .transpose()
            .map_err(|_| corrupt())?,
        conversation: current.conversation.conversation_id.as_deref(),
        status: current.status.name(),
        creation: [
            &current.creation_key,
            &current.creation_fingerprint,
            &current.created_at,
        ],
        owner: current.owner.as_str(),
        sandbox: current.sandbox_id.as_str(),
        workspace: current.workspace_id.as_str(),
    });
    let mut bound = doc! { (guard.id.0): guard.id.1 };
    bound.extend(positions(&guard.positions));
    bound.insert(guard.generation.0, guard.generation.1);
    bound.insert(guard.conversation.0, guard.conversation.1);
    for (name, value) in guard.names {
        bound.insert(name, value);
    }
    for name in guard.absent {
        bound.insert(name, absent());
    }
    Ok((
        doc! {"$and":[aggregate.filter, bound, source_format]},
        doc! {"$set":fields,"$unset":{INTEGRITY_FIELD:""}},
    ))
}

// formal: no decision — Encode the planned integers in their order.
fn positions(positions: &[(&'static str, i64)]) -> Document {
    positions
        .iter()
        .map(|(name, value)| ((*name).to_owned(), Bson::Int64(*value)))
        .collect()
}

// formal: no decision — Encode the condition that a field is absent.
fn absent() -> Document {
    doc! {"$exists":false}
}

#[doc(hidden)]
// formal: core — Encode the four planned log fields in their order. | BSON | Write each term of the rule in its BSON form. Also decided by agent_log_segments::writer_commit::fields::log_envelope. | agent_log_segments::writer_commit::fields::field_term
pub fn envelope_fields(envelope: &LogEnvelope<'_>, place: FieldPlace) -> Document {
    [
        (envelope.version.0, Some(Bson::Int64(envelope.version.1))),
        (envelope.format.0, envelope.format.1.map(Bson::from)),
        (
            envelope.incarnation.0,
            envelope.incarnation.1.map(Bson::from),
        ),
        (envelope.head.0, envelope.head.1.map(Bson::Int64)),
    ]
    .into_iter()
    .filter_map(|(name, planned)| {
        let value = match field_term(place, planned) {
            FieldTerm::Value(value) => value,
            FieldTerm::MustBeAbsent => Bson::Document(absent()),
            FieldTerm::Omitted => return None,
        };
        Some((name.to_owned(), value))
    })
    .collect()
}

// formal: core — Report a duplicate key as a conflict only for a resolved write. | MongoDB driver | Read the commit label and the duplicate-key code of the same error. | agent_log_segments::writer_commit::fields::write_failure
fn classify(error: mongodb::error::Error) -> TransactionLogError {
    match write_failure(
        error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
        is_duplicate_key(&error),
    ) {
        WriteFailure::Conflict => SandboxStoreError::Conflict.into(),
        WriteFailure::Driver => TransactionLogError::Driver(error),
    }
}
