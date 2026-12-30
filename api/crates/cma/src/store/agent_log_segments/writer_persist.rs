//! Apply one validated publication plan in the caller's transaction. Any error
//! requires aborting the whole transaction, including the caller's domain writes.
use super::*;
use crate::store::agent_log_segments::{
    collections::collection, corrupt, EVIDENCE, HEADS, PROJECTIONS, PUBLICATIONS, SEGMENTS,
};
use crate::store::{agents::agent_replacement_fields, sandbox_mongo::is_duplicate_key};
use cma_core_store::agent_log_storage::publication_cas::{self, projection_filter};
use mongodb::bson;

pub(super) async fn persist(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    prepared: PreparedPublication,
    aggregate: AggregateUpdate,
) -> Result<Publication, TransactionLogError> {
    scope.require(&prepared.transaction)?;
    if store.agents.namespace().db != prepared.database {
        return Err(SandboxStoreError::Conflict.into());
    }
    let (filter, update) = aggregate_update(&prepared, aggregate)?;
    let session = scope.session();
    let database = store.client.database(&store.agents.namespace().db);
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
    if written.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }

    // Exact original buffers used for planning are inserted unchanged. There is
    // one global sequence interval and no independently durable successor/seal.
    if !prepared.batch.rows().is_empty() {
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_many(prepared.batch.rows())
            .session(&mut *session)
            .await
            .map_err(classify)?;
    }
    if let Some(seal) = &prepared.plan.seal {
        collection(store, SEGMENTS)
            .insert_one(bson::serialize_to_document(seal).map_err(|_| corrupt())?)
            .session(&mut *session)
            .await
            .map_err(classify)?;
    }
    let head = bson::serialize_to_document(&prepared.plan.head).map_err(|_| corrupt())?;
    match prepared.source {
        SourceFormat::Legacy => {
            collection(store, HEADS)
                .insert_one(head)
                .session(&mut *session)
                .await
                .map_err(classify)?;
            collection(store, PROJECTIONS)
                .insert_one(prepared.delta.projection)
                .session(&mut *session)
                .await
                .map_err(classify)?;
        }
        SourceFormat::Segmented => {
            let heads = collection(store, HEADS);
            let matched = heads
                .replace_one(
                    bson::serialize_to_document(&prepared.before).map_err(|_| corrupt())?,
                    head,
                )
                .session(&mut *session)
                .await
                .map_err(classify)?
                .matched_count;
            if matched != 1 {
                return Err(SandboxStoreError::Conflict.into());
            }
            let matched = collection(store, PROJECTIONS)
                .replace_one(
                    projection_filter(
                        &prepared.before,
                        prepared.delta.expected_through,
                        prepared.delta.expected_revision,
                    ),
                    prepared.delta.projection,
                )
                .session(&mut *session)
                .await
                .map_err(classify)?
                .matched_count;
            if matched != 1 {
                return Err(SandboxStoreError::Conflict.into());
            }
        }
    }
    if let Some(proof) = prepared.active_proof {
        super::super::active_proof::persist(&proof, store, session).await?;
    }
    for write in prepared.evidence {
        let evidence = collection(store, EVIDENCE);
        if let Some(before) = write.before {
            if evidence
                .replace_one(before, write.after)
                .session(&mut *session)
                .await
                .map_err(classify)?
                .matched_count
                != 1
            {
                return Err(SandboxStoreError::Conflict.into());
            }
        } else {
            evidence
                .insert_one(write.after)
                .session(&mut *session)
                .await
                .map_err(classify)?;
        }
    }
    collection(store, PUBLICATIONS)
        .insert_one(bson::serialize_to_document(&prepared.receipt).map_err(|_| corrupt())?)
        .session(session)
        .await
        .map_err(classify)?;
    Ok(prepared.receipt)
}

/// Queue every write of a validated segmented publication onto the caller's
/// ordered multi-collection retirement `bulk_write` batch, preserving exact
/// CAS filters, raw BSON log bytes, and duplicate-key error classes.
pub(super) fn plan_persist_writes(
    store: &MongoSandboxStore,
    scope: &TransactionScope<'_>,
    prepared: PreparedPublication,
    aggregate: AggregateUpdate,
    batch: &mut crate::store::native_retirement_action::bulk_batch::RetirementWriteBatch,
) -> Result<Publication, TransactionLogError> {
    use crate::store::native_retirement_action::bulk_batch::{
        raw_doc_to_exact_document, WriteCheck, WriteErrorClass,
    };
    use mongodb::Namespace;

    scope.require(&prepared.transaction)?;
    let db = store.agents.namespace().db;
    if db != prepared.database || prepared.permit.is_some() {
        return Err(SandboxStoreError::Conflict.into());
    }
    let (filter, update) = aggregate_update(&prepared, aggregate)?;
    batch.push_update_one(
        store.agents.namespace(),
        filter,
        update,
        false,
        WriteCheck::MatchedOne,
        WriteErrorClass::SegmentedLog,
    );
    for raw in prepared.batch.rows() {
        let document = raw_doc_to_exact_document(raw).map_err(|error| match error {
            crate::store::sandbox_transactions::ApplyError::Domain(domain) => {
                TransactionLogError::Domain(domain)
            }
            crate::store::sandbox_transactions::ApplyError::Driver(driver) => {
                TransactionLogError::Driver(driver)
            }
        })?;
        batch.push_insert(
            store.agent_log.namespace(),
            document,
            WriteErrorClass::SegmentedLog,
        );
    }
    if let Some(seal) = &prepared.plan.seal {
        batch.push_insert(
            Namespace::new(&db, SEGMENTS),
            bson::serialize_to_document(seal).map_err(|_| corrupt())?,
            WriteErrorClass::SegmentedLog,
        );
    }
    let head = bson::serialize_to_document(&prepared.plan.head).map_err(|_| corrupt())?;
    match prepared.source {
        SourceFormat::Legacy => {
            batch.push_insert(
                Namespace::new(&db, HEADS),
                head,
                WriteErrorClass::SegmentedLog,
            );
            batch.push_insert(
                Namespace::new(&db, PROJECTIONS),
                prepared.delta.projection,
                WriteErrorClass::SegmentedLog,
            );
        }
        SourceFormat::Segmented => {
            batch.push_replace_one(
                Namespace::new(&db, HEADS),
                bson::serialize_to_document(&prepared.before).map_err(|_| corrupt())?,
                head,
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::SegmentedLog,
            );
            batch.push_replace_one(
                Namespace::new(&db, PROJECTIONS),
                projection_filter(
                    &prepared.before,
                    prepared.delta.expected_through,
                    prepared.delta.expected_revision,
                ),
                prepared.delta.projection,
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::SegmentedLog,
            );
        }
    }
    if let Some(proof) = prepared.active_proof {
        let (proof_filter, proof_doc) = proof.write_spec()?;
        batch.push_replace_one(
            Namespace::new(&db, super::super::active_proof::COLLECTION),
            proof_filter,
            proof_doc,
            true,
            WriteCheck::MatchedOneOrUpserted,
            WriteErrorClass::Default,
        );
    }
    for write in prepared.evidence {
        let ns = Namespace::new(&db, EVIDENCE);
        if let Some(before) = write.before {
            batch.push_replace_one(
                ns,
                before,
                write.after,
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::SegmentedLog,
            );
        } else {
            batch.push_insert(ns, write.after, WriteErrorClass::SegmentedLog);
        }
    }
    batch.push_insert(
        Namespace::new(&db, PUBLICATIONS),
        bson::serialize_to_document(&prepared.receipt).map_err(|_| corrupt())?,
        WriteErrorClass::SegmentedLog,
    );
    Ok(prepared.receipt)
}

fn aggregate_update(
    prepared: &PreparedPublication,
    aggregate: AggregateUpdate,
) -> Result<(Document, Document), SandboxStoreError> {
    let canonical = agent_replacement_fields(&prepared.next)?;
    publication_cas::aggregate_update(
        &prepared.current,
        prepared.next.conversation.last_seq,
        prepared.source,
        &prepared.before,
        &prepared.plan.head,
        &canonical,
        aggregate,
    )
}

fn classify(error: mongodb::error::Error) -> TransactionLogError {
    if !error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)
        && is_duplicate_key(&error)
    {
        SandboxStoreError::Conflict.into()
    } else {
        TransactionLogError::Driver(error)
    }
}

#[cfg(test)]
#[path = "writer_persist_tests.rs"]
mod tests;
