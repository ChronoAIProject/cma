//! Commit Document metadata and its immutable source marker in one transaction.
use super::CommitOutcome;
use super::{
    mongo::{decode, encode, MongoDocumentStore},
    object_authority::Authority,
    quota::{object_row, IO},
    reclamation_slots,
};
use crate::document_artifacts::{
    digest, DocumentError, DocumentSourceFence, DocumentSourceReservation, DocumentSourceWrite,
    StoredDocument,
};
use cma_am_mongo_primitives::transactions::{is_confirmed_body_retry, is_duplicate_key};
use mongodb::{
    bson::{doc, DateTime, Document, Timestamp},
    error::UNKNOWN_TRANSACTION_COMMIT_RESULT,
    options::ReadConcern,
    ClientSession, Collection,
};

const ATTEMPTS: usize = 5;

struct Publication<'a> {
    record: &'a StoredDocument,
    metadata: Document,
    source: &'a DocumentSourceReservation,
    fence: Option<&'a DocumentSourceFence>,
    reservation: Document,
    marker: Document,
    edit: Option<(i64, &'a str, &'a str)>,
}

// formal: blocked — tokio::time::timeout bounds Publication::run after preparation.
pub(super) async fn publish(
    store: &MongoDocumentStore,
    record: &StoredDocument,
    write: &DocumentSourceWrite,
    edit: Option<(u64, &str)>,
) -> Result<bool, DocumentError> {
    let publication = prepare(record, &write.source, write.fence.as_ref(), edit)?;
    tokio::time::timeout(IO, publication.run(store))
        .await
        .map_err(|_| {
            tracing::warn!(target: "cma::document_artifacts::source_commit", "document source publication reached its transaction deadline");
            DocumentError::Unavailable
        })?
}

// formal: blocked — BTreeMap::get supplies the keyed edit receipt, SHA-256 supplies owner identity and BSON encode prepares storage. edit_metadata and references check the exact receipt and immutable reference.
fn prepare<'a>(
    record: &'a StoredDocument,
    source: &'a DocumentSourceReservation,
    fence: Option<&'a DocumentSourceFence>,
    edit: Option<(u64, &'a str)>,
) -> Result<Publication<'a>, DocumentError> {
    let metadata = encode(record)?;
    let reservation = object_row(source)?;
    crate::rules::publication_source(
        source.owner_hash == digest(record.metadata.owner_subject.as_bytes()),
        source.document_id == record.metadata.id
            && references(record, record.metadata.revision, source),
        record.metadata.revision,
        record.metadata.source_revision,
        edit.map(|(expected, _)| expected),
    )?;
    let edit = match edit {
        Some((expected, key)) => {
            let receipt = record.receipts.get(key).ok_or(DocumentError::Corrupt)?;
            crate::rules::edit_metadata(&receipt.outcome.document, &record.metadata)?;
            Some((expected as i64, key, receipt.fingerprint.as_str()))
        }
        None => None,
    };
    Ok(Publication {
        record,
        metadata,
        source,
        fence,
        reservation,
        marker: source_marker(source),
        edit,
    })
}

#[cfg(test)]
pub(super) async fn reconcile_after_majority_read(
    store: &MongoDocumentStore,
    record: &StoredDocument,
    source: &DocumentSourceReservation,
    edit: Option<(u64, &str)>,
) -> Result<bool, DocumentError> {
    let ledger = store.quota(true).rows;
    let mut session = ledger.client().start_session().await.unwrap();
    ledger
        .find_one(doc! { "_id": &source_marker(source)["_id"] })
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    let time = session.operation_time().unwrap();
    prepare(record, source, None, edit)?
        .reconcile(&store.rows, &ledger, time)
        .await
}

// formal: no decision — Build the publication marker from the source identity.
pub(super) fn source_marker(source: &DocumentSourceReservation) -> Document {
    doc! {
        "_id": format!("source_commit:{}:{}:{}", source.owner_hash, source.document_id, source.sha256),
        "document_schema_version": 1_i64,
        "kind": "source_commit",
        "owner_hash": &source.owner_hash,
        "document_id": &source.document_id,
        "sha256": &source.sha256,
        "bytes": source.bytes as i64,
    }
}

// formal: core — Supply the immutable revision fields and generated key to the exact reference rule. | rules::references
fn references(record: &StoredDocument, revision: u64, source: &DocumentSourceReservation) -> bool {
    crate::rules::references(
        &record.revisions,
        revision,
        &source.sha256,
        source.bytes,
        &source.object_key(),
    )
}

enum WriteError {
    Driver(mongodb::error::Error),
    Domain(DocumentError),
}

impl From<mongodb::error::Error> for WriteError {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl Publication<'_> {
    // formal: blocked — MongoDocumentHooks::commit_transaction supplies committed, retry, unknown or failed. ClientSession::operation_time binds an unknown outcome to majority reconciliation.
    async fn run(&self, store: &MongoDocumentStore) -> Result<bool, DocumentError> {
        let ledger = store.quota(true).rows;
        for _ in 0..ATTEMPTS {
            let mut session = store
                .rows
                .client()
                .start_session()
                .await
                .map_err(super::quota::unavailable)?;
            match store.hooks.start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) if is_confirmed_body_retry(&error) => continue,
                Err(_) => return Err(DocumentError::Unavailable),
            }
            let result = self.write(store, &ledger, &mut session).await;
            match result {
                Ok(true) => {}
                result => {
                    if store.hooks.abort_guarded(&mut session).await.is_err() {
                        tracing::warn!(target: "cma::document_artifacts::source_commit", "document source publication abort was not acknowledged");
                    }
                    match result {
                        Ok(applied) => return Ok(applied),
                        Err(WriteError::Driver(error)) if is_confirmed_body_retry(&error) => {
                            continue;
                        }
                        Err(WriteError::Driver(_)) => return Err(DocumentError::Unavailable),
                        Err(WriteError::Domain(error)) => return Err(error),
                    }
                }
            }
            match store.hooks.commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(true),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(_) => {
                    tracing::debug!(target: "cma::document_artifacts::source_commit", "reconciling an uncertain document source publication");
                    let time = session.operation_time().ok_or(DocumentError::Unavailable)?;
                    return self.reconcile(&store.rows, &ledger, time).await;
                }
                CommitOutcome::Failed(_) => return Err(DocumentError::Unavailable),
            }
        }
        tracing::warn!(target: "cma::document_artifacts::source_commit", "document source publication exhausted transaction retries");
        Err(DocumentError::Unavailable)
    }

    // formal: blocked — MongoDB find_one, update_one, replace_one and insert_one operate under one ClientSession. BSON equality binds reservations and legacy markers. Actual owner fence, publication CAS and ordered slot writes remain open.
    async fn write(
        &self,
        store: &MongoDocumentStore,
        ledger: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<bool, WriteError> {
        let rows = &store.rows;
        // Establish the transaction on a read so cancelling its first command
        // cannot strand a lock on the Document.
        if ledger
            .find_one(doc! { "_id": &self.reservation["_id"] })
            .session(&mut *session)
            .await?
            .as_ref()
            != Some(&self.reservation)
        {
            return Err(WriteError::Domain(DocumentError::Corrupt));
        }
        let state = ledger
            .find_one(doc! {"_id":super::quota::STATE})
            .session(&mut *session)
            .await?
            .ok_or(WriteError::Domain(DocumentError::Unavailable))?;
        if state.contains_key("storage_namespace_sha256")
            || super::quota::generation_enabled(&state).map_err(WriteError::Domain)?
        {
            super::reclamation_binding::Binding::read(
                &state,
                store
                    .configured_namespace()
                    .ok_or(WriteError::Domain(DocumentError::Unavailable))?,
            )
            .map_err(WriteError::Domain)?;
        }
        // The legacy marker branch must compete with a reclamation claim too.
        let owner = super::quota::owner_id(&self.source.owner_hash);
        if ledger
            .update_one(
                doc! {"_id":owner,"document_schema_version":1_i64,"kind":"owner"},
                doc! {"$inc":{"fence":1_i64}},
            )
            .session(&mut *session)
            .await?
            .matched_count
            != 1
        {
            return Err(WriteError::Domain(DocumentError::Corrupt));
        }
        if let Some((expected, _, _)) = self.edit {
            let result = rows
                .replace_one(
                    doc! {
                        "_id": &self.record.metadata.id,
                        "owner_subject": &self.record.metadata.owner_subject,
                        "revision": expected,
                    },
                    self.metadata.clone(),
                )
                .session(&mut *session)
                .await?;
            if result.matched_count == 0 {
                return Ok(false);
            }
        } else if let Err(error) = rows
            .insert_one(self.metadata.clone())
            .session(&mut *session)
            .await
        {
            if is_duplicate_key(&error) && !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
            {
                return Ok(false);
            }
            return Err(error.into());
        }

        match ledger
            .find_one(doc! { "_id": &self.marker["_id"] })
            .session(&mut *session)
            .await?
        {
            Some(row) if row == self.marker && self.fence.is_none() => {}
            Some(row) => {
                let mut authority = Authority::decode(&row).map_err(WriteError::Domain)?;
                let fence = self
                    .fence
                    .ok_or(WriteError::Domain(DocumentError::Unavailable))?;
                if authority.source != *self.source {
                    return Err(WriteError::Domain(DocumentError::Corrupt));
                }
                let expected = authority.condition();
                authority
                    .publish(fence.generation(), fence.reservation_id(), DateTime::now())
                    .map_err(WriteError::Domain)?;
                if ledger
                    .replace_one(expected, authority.encoded())
                    .session(&mut *session)
                    .await?
                    .matched_count
                    != 1
                {
                    return Err(WriteError::Domain(DocumentError::Conflict));
                }
                reclamation_slots::publish(ledger, self.source, &mut *session)
                    .await
                    .map_err(|error| match error {
                        super::quota::QuotaError::Driver(error) => WriteError::Driver(error),
                        super::quota::QuotaError::Domain(error) => WriteError::Domain(error),
                    })?;
            }
            None if self.fence.is_none() => {
                // A future claim for an unpublished object must use this same identity.
                ledger
                    .insert_one(self.marker.clone())
                    .session(&mut *session)
                    .await?;
            }
            None => return Err(WriteError::Domain(DocumentError::Corrupt)),
        }
        Ok(true)
    }

    // formal: blocked — MongoDB snapshot_time and find_one supply the majority record at the observed operation time. BTreeMap::get supplies the edit receipt. operation_evidence, legacy_marker and reconciled check the exact replay evidence and result.
    async fn reconcile(
        &self,
        rows: &Collection<Document>,
        ledger: &Collection<Document>,
        time: Timestamp,
    ) -> Result<bool, DocumentError> {
        let mut snapshot = rows
            .client()
            .start_session()
            .snapshot(true)
            .snapshot_time(time)
            .await
            .map_err(super::quota::unavailable)?;
        let raw = rows
            .find_one(doc! { "_id": &self.record.metadata.id })
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .await
            .map_err(super::quota::unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        let deleted = super::deletion::decode_audit(&raw)?;
        let terminal = deleted.is_some();
        let current = match deleted {
            Some((_, audit)) => audit,
            None => decode(&raw)?,
        };
        let edit = self.edit.map(|(_, key, fingerprint)| {
            (
                fingerprint,
                current.receipts.get(key).map(|receipt| {
                    (
                        receipt.fingerprint.as_str(),
                        receipt.outcome.document.revision,
                    )
                }),
            )
        });
        let exact = crate::rules::operation_evidence(
            (
                &current.creation_fingerprint,
                &self.record.creation_fingerprint,
            ),
            edit,
            self.record.metadata.revision,
        );
        crate::rules::replay_evidence(
            &current.metadata.owner_subject,
            &self.record.metadata.owner_subject,
            exact,
            references(&current, self.record.metadata.revision, self.source),
        )?;
        let row = ledger
            .find_one(doc! { "_id": &self.marker["_id"] })
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .await
            .map_err(super::quota::unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        let evidence = if !crate::rules::legacy_marker(row == self.marker, self.fence.is_some()) {
            let authority = Authority::decode(&row)?;
            let compatible = self.fence.map_or(authority.generation == 1, |fence| {
                authority.generation == fence.generation()
                    && authority.reservation == fence.reservation_id()
            });
            crate::rules::commit_evidence(
                compatible,
                authority.state,
                terminal,
                authority.source == *self.source,
            )
        } else {
            Ok(())
        };
        // Another attempt with the same key could have supplied the durable
        // response. Reload it through the normal creation or receipt replay.
        crate::rules::reconciled(evidence)
    }
}
