//! Commit Document metadata and its immutable source marker in one transaction.
use super::hooks::commit_state;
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

use crate::rules::CommitAction;

use crate::rules::mongo_write::{
    document_cas, source_commit_attempt_plan, document_write_action, publication_marker_write,
    publication_namespace, write_failure, DocumentAttemptPlan, DocumentWriteAction,
    MarkerWrite, SourceCommitAttempts, WriteFailure,
};
use super::write_plan::{document_filter, owner_update};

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

// formal: core — BTreeMap::get supplies the keyed edit receipt, SHA-256 supplies owner identity and BSON encode prepares storage. publication_input and edit_metadata check the exact source, revision, immutable reference and receipt frame, and bson_revision checks the BSON revision width. | rules::mongo_records::bson_revision
fn prepare<'a>(
    record: &'a StoredDocument,
    source: &'a DocumentSourceReservation,
    fence: Option<&'a DocumentSourceFence>,
    edit: Option<(u64, &'a str)>,
) -> Result<Publication<'a>, DocumentError> {
    let metadata = encode(record)?;
    let reservation = object_row(source)?;
    crate::rules::publication_input(
        &record.metadata,
        &record.revisions,
        source,
        &digest(record.metadata.owner_subject.as_bytes()),
        &source.object_key(),
        edit.map(|(expected, _)| expected),
    )?;
    let edit = match edit {
        Some((expected, key)) => {
            let receipt = record.receipts.get(key).ok_or(DocumentError::Corrupt)?;
            crate::rules::edit_metadata(&receipt.outcome.document, &record.metadata)?;
            Some((crate::rules::mongo_records::bson_revision(expected)?, key, receipt.fingerprint.as_str()))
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
        "_id": super::object_authority::key(source),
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
    // formal: core — MongoDocumentHooks::commit_transaction supplies the driver outcome. source_commit_attempt_plan binds the attempt cap and exhaustion, and write_failure and document_write_action bind the attempt and abort choices. source_commit_outcome requires reconciliation for Unknown. ClientSession::operation_time supplies the snapshot time. | rules::mongo_write::document_write_action
    async fn run(&self, store: &MongoDocumentStore) -> Result<bool, DocumentError> {
        let ledger = store.quota(true).rows;
        let attempts = source_commit_attempt_plan();
        for _ in attempts.attempts() {
            let mut session = store
                .rows
                .client()
                .start_session()
                .await
                .map_err(super::quota::unavailable)?;
            match store.hooks.start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) => {
                    write_failure(WriteFailure::Driver { confirmed_retry: is_confirmed_body_retry(&error) })?;
                    continue;
                }
            }
            let staged = self.write(store, &ledger, &attempts, &mut session).await;
            let observation = staged.map_err(|error| match error {
                WriteError::Driver(error) => WriteFailure::Driver {
                    confirmed_retry: is_confirmed_body_retry(&error),
                },
                WriteError::Domain(error) => WriteFailure::Domain(error),
            });
            let action = document_write_action(observation);
            if !matches!(action, DocumentWriteAction::Commit) && store.hooks.abort_guarded(&mut session).await.is_err() {
                tracing::warn!(target: "cma::document_artifacts::source_commit", "document source publication abort was not acknowledged");
            }
            match action {
                DocumentWriteAction::Commit => {}
                DocumentWriteAction::AbortAndReturn(result) => return result,
                DocumentWriteAction::AbortAndRetry => continue,
            }
            let state = commit_state(store.hooks.commit_transaction(&mut session).await);
            match attempts.source_commit_outcome(state)? {
                CommitAction::Return(applied) => return Ok(applied),
                CommitAction::Retry => continue,
                CommitAction::Reconcile => {
                    tracing::debug!(target: "cma::document_artifacts::source_commit", "reconciling an uncertain document source publication");
                    let time = session.operation_time().ok_or(DocumentError::Unavailable)?;
                    return self.reconcile(&store.rows, &ledger, time).await;
                }
            }
        }
        tracing::warn!(target: "cma::document_artifacts::source_commit", "document source publication exhausted transaction retries");
        Err(attempts.exhausted())
    }

    // formal: core — MongoDB find_one, update_one, replace_one and insert_one operate under one ClientSession. BSON equality binds reservations and legacy markers. owner_fenced and source_identity check the matched owner and exact source. transaction_insert_miss preserves the original uncertain duplicate. publication_cas checks the live match. publication_namespace, publication_owner_fence, document_cas and publication_marker_write bind the preceding admission and selectors. Slot writes still depend on the session. | rules::mongo_write::publication_marker_write
    async fn write(
        &self,
        store: &MongoDocumentStore,
        ledger: &Collection<Document>,
        attempts: &DocumentAttemptPlan<SourceCommitAttempts>,
        session: &mut ClientSession,
    ) -> Result<bool, WriteError> {
        let rows = &store.rows;
        // Establish the transaction on a read so cancelling its first command
        // cannot strand a lock on the Document.
        let charge = ledger
            .find_one(doc! { "_id": &self.reservation["_id"] })
            .session(&mut *session)
            .await?;
        crate::rules::required_charge(charge.as_ref() == Some(&self.reservation))
            .map_err(WriteError::Domain)?;
        let state = ledger
            .find_one(doc! {"_id":super::quota::STATE})
            .session(&mut *session)
            .await?
            .ok_or(WriteError::Domain(DocumentError::Unavailable))?;
        if let Some(namespace) = publication_namespace(
            state.contains_key("storage_namespace_sha256"),
            state.contains_key("source_generations"),
            state.get_bool("source_generations").ok(),
            store.configured_namespace(),
        ).map_err(WriteError::Domain)? {
            super::reclamation_binding::Binding::read(&state, namespace)
                .map_err(WriteError::Domain)?;
        }
        // The legacy marker branch must compete with a reclamation claim too.
        let (selector, increment) = owner_update(attempts.publication_owner_fence(&self.source.owner_hash));
        let update = ledger
            .update_one(selector, increment)
            .session(&mut *session)
            .await?;
        crate::rules::owner_fenced(update.matched_count).map_err(WriteError::Domain)?;
        if let Some((expected, _, _)) = self.edit {
            let result = rows
                .replace_one(
                    document_filter(document_cas(
                        &self.record.metadata.id,
                        &self.record.metadata.owner_subject,
                        expected,
                    )),
                    self.metadata.clone(),
                )
                .session(&mut *session)
                .await?;
            if !crate::rules::publication_cas(result.matched_count) {
                return Ok(false);
            }
        } else if let Err(error) = rows
            .insert_one(self.metadata.clone())
            .session(&mut *session)
            .await
        {
            if crate::rules::transaction_insert_miss(
                is_duplicate_key(&error),
                error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
            ) {
                return Ok(false);
            }
            return Err(error.into());
        }

        let marker = ledger
            .find_one(doc! { "_id": &self.marker["_id"] })
            .session(&mut *session)
            .await?
            .map(|row| {
                let exact = row == self.marker;
                (row, exact)
            });
        match publication_marker_write(marker, self.fence.is_some()).map_err(WriteError::Domain)? {
            MarkerWrite::Keep => {}
            MarkerWrite::Publish(row) => {
                let mut authority = Authority::decode(&row).map_err(WriteError::Domain)?;
                let fence = self
                    .fence
                    .ok_or(WriteError::Domain(DocumentError::Unavailable))?;
                if !crate::rules::source_identity(&authority.source, self.source) {
                    return Err(WriteError::Domain(DocumentError::Corrupt));
                }
                let expected = authority.condition();
                authority
                    .publish(fence.generation(), fence.reservation_id(), DateTime::now())
                    .map_err(WriteError::Domain)?;
                let replaced = ledger
                    .replace_one(expected, authority.encoded())
                    .session(&mut *session)
                    .await?;
                crate::rules::authority_replaced(replaced.matched_count)
                    .map_err(WriteError::Domain)?;
                reclamation_slots::publish(ledger, self.source, &mut *session)
                    .await
                    .map_err(|error| match error {
                        super::quota::QuotaError::Driver(error) => WriteError::Driver(error),
                        super::quota::QuotaError::Domain(error) => WriteError::Domain(error),
                    })?;
            }
            MarkerWrite::InsertLegacy => {
                // A future claim for an unpublished object must use this same identity.
                ledger
                    .insert_one(self.marker.clone())
                    .session(&mut *session)
                    .await?;
            }
        }
        Ok(true)
    }

    // formal: blocked — MongoDB snapshot_time and find_one supply the majority record at the observed operation time. BTreeMap::get supplies the edit receipt. operation_evidence, legacy_marker, publication_custody and reconciled check replay and exact reservation evidence.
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
            crate::rules::publication_custody(
                &authority,
                self.source,
                self.fence
                    .map(|fence| (fence.generation(), fence.reservation_id())),
                terminal,
            )
        } else {
            Ok(())
        };
        // Another attempt with the same key could have supplied the durable
        // response. Reload it through the normal creation or receipt replay.
        crate::rules::reconciled(evidence)
    }
}
