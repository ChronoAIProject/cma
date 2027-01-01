//! Gap-free Mongo event stream for sandbox lifecycle changes.

use crate::store::transaction_terminal::GuardedTerminal as _;
pub(super) use cma_core_store::sandbox_storage::event_append::EventAppendError as TransactionEventError;
use cma_core_store::sandbox_storage::event_append::EventParentSchema;
use cma_core_store::sandbox_storage::event_reads::event_sequence_index;
pub(super) use cma_core_store::sandbox_storage::event_records::{
    event_document, event_id, read_event,
};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStoreError};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection, IndexModel};

use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, TRANSACTION_ATTEMPTS,
};

pub(super) fn sandbox_event_indexes() -> Vec<IndexModel> {
    std::iter::once(event_sequence_index())
        .chain(super::retained_reopen::receipt_indexes())
        .collect()
}

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, sandbox_event_indexes())
        .await
        .map(|_| ())
        .map_err(|error| {
            layer2_core::StoreError::Unavailable(format!("sandbox event indexes: {error}"))
        })
}

const PARENT_SCHEMA: EventParentSchema = EventParentSchema {
    query: super::work_schema::query,
    require: super::work_schema::require,
};

pub(super) async fn append_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
) -> Result<SandboxEvent, TransactionEventError> {
    append_with_receipt(store, session, sandbox_id, appended_at, kind, None).await
}

/// Append and meter a lifecycle event against the revision replaced in this transaction.
// formal: blocked — Meter the new event sequence against the supplied predecessor revision on the caller session. | MongoDB session | Forward the exact replaced revision on the caller session to the event and Usage writer, which uses cma_usage::sandbox_usage::observe for a matching watermark. | store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::commit_tests::pause_takeover_preserves_suspend_authority_and_publishes_one_terminal_event
pub(super) async fn append_after_revision_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    previous_revision: u64,
) -> Result<SandboxEvent, TransactionEventError> {
    append_metered(
        store,
        session,
        sandbox_id,
        appended_at,
        kind,
        None,
        Some(previous_revision),
    )
    .await
}

pub(super) async fn append_with_receipt(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    receipt: Option<Document>,
) -> Result<SandboxEvent, TransactionEventError> {
    append_metered(store, session, sandbox_id, appended_at, kind, receipt, None).await
}

/// Core Store writes the event. Usage follows from the same row in the same transaction.
// formal: blocked — Meter the exact event written on the caller session using its expected Usage revision. | MongoDB session | Feed the exact saved event and aggregate to the Usage writer on the same session. It uses cma_usage::sandbox_usage::observe for a matching watermark. | store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::commit_tests::pause_takeover_preserves_suspend_authority_and_publishes_one_terminal_event
async fn append_metered(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    receipt: Option<Document>,
    previous_revision: Option<u64>,
) -> Result<SandboxEvent, TransactionEventError> {
    let (event, document) = store
        .core()
        .append_sandbox_event_row(
            session,
            sandbox_id,
            appended_at,
            kind,
            receipt,
            PARENT_SCHEMA,
        )
        .await?;
    super::sandbox_usage::lifecycle_event_for_document(
        store,
        session,
        &document,
        &event,
        previous_revision,
    )
    .await?;
    Ok(event)
}

/// Append a validated grant revision using its scoped usage reader.
pub(super) async fn append_access_grant_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
) -> Result<SandboxEvent, TransactionEventError> {
    let (event, document) = store
        .core()
        .append_sandbox_access_grant_event(session, sandbox_id, appended_at, kind, PARENT_SCHEMA)
        .await?;
    super::sandbox_usage::lifecycle_event_for_access_grant_document(
        store, session, &document, &event, None,
    )
    .await?;
    Ok(event)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn append_after_sandbox_update(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    aggregate: &Document,
    sandbox_id: &SandboxId,
    first_seq: u64,
    appended_at: &str,
    kinds: Vec<SandboxEventKind>,
    prefetched_usage: Option<Option<Document>>,
) -> Result<layer2_core::sandbox::Sandbox, TransactionEventError> {
    let events = store
        .core()
        .append_sandbox_events_after_update(
            session,
            aggregate,
            sandbox_id,
            first_seq,
            appended_at,
            kinds,
            PARENT_SCHEMA,
        )
        .await?;
    super::sandbox_usage::lifecycle_events_for_document_with_usage(
        store,
        session,
        aggregate,
        &events,
        None,
        prefetched_usage,
    )
    .await
}

pub(super) async fn validate_in_transaction(
    store: &MongoSandboxStore,
    sandbox_id: &SandboxId,
    last_seq: u64,
    session: &mut ClientSession,
) -> Result<(), TransactionEventError> {
    let mut read = super::mongo_read_telemetry::Read::find(store.sandbox_events.name());
    store
        .core()
        .validate_sandbox_events_in(sandbox_id, last_seq, session, |bytes| read.document(bytes))
        .await?;
    read.complete();
    Ok(())
}

pub(super) async fn reconcile_event(
    store: &MongoSandboxStore,
    expected: &SandboxEvent,
) -> Result<Option<SandboxEvent>, SandboxStoreError> {
    store.core().confirm_sandbox_event(expected).await
}

pub(super) async fn reconcile_event_with_snapshot_session(
    store: &MongoSandboxStore,
    expected: &SandboxEvent,
    session: &mut ClientSession,
) -> Result<Option<SandboxEvent>, SandboxStoreError> {
    store
        .core()
        .confirm_sandbox_event_in(expected, session)
        .await
}

#[async_trait::async_trait]
impl SandboxEventStore for MongoSandboxStore {
    async fn lifecycle_retry_started_at(
        &self,
        sandbox_id: &SandboxId,
        admitted_at: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        self.core()
            .lifecycle_retry_started_at(sandbox_id, admitted_at)
            .await
    }

    async fn append_sandbox_event(
        &self,
        sandbox_id: &SandboxId,
        appended_at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, SandboxStoreError> {
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
            };
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
            let event = match append_in_transaction(
                self,
                &mut session,
                sandbox_id,
                appended_at.clone(),
                kind.clone(),
            )
            .await
            {
                Ok(event) => event,
                Err(TransactionEventError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(TransactionEventError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(TransactionEventError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(event),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    let snapshot_time = session.operation_time().ok_or_else(|| {
                        SandboxStoreError::Unavailable(format!(
                            "sandbox event commit remained unknown without an operation time: {error}"
                        ))
                    })?;
                    let commit_error = error.to_string();
                    let unresolved_error = commit_error.clone();
                    let store = self.clone();
                    return wait_for_reconciliation("sandbox event commit", async move {
                        store
                            .core()
                            .confirm_unknown_event_append(
                                &event,
                                snapshot_time,
                                super::work_schema::require,
                            )
                            .await?
                            .ok_or_else(|| {
                                SandboxStoreError::Unavailable(format!(
                                    "sandbox event commit remained unknown: {unresolved_error}"
                                ))
                            })
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxStoreError::Unavailable(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    })?;
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(SandboxStoreError::Unavailable(format!(
            "sandbox event transaction exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }

    async fn sandbox_events(
        &self,
        sandbox_id: &SandboxId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<SandboxEvent>, SandboxStoreError> {
        let Some(page) = self
            .core()
            .sandbox_event_page(sandbox_id, after, limit, super::work_schema::require)
            .await?
        else {
            return Ok(Vec::new());
        };
        // An empty range never queries the events, so it is not counted as a read.
        let mut read = super::mongo_read_telemetry::Read::find(self.sandbox_events.name());
        let events = self
            .core()
            .read_sandbox_event_page(sandbox_id, page, |bytes| read.document(bytes))
            .await?;
        read.complete();
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_core_store::sandbox_storage::event_reads::verify_contiguous;
    use mongodb::bson::doc;

    #[test]
    fn event_index_and_gap_detector_are_exact() {
        let index = sandbox_event_indexes().remove(0);
        assert_eq!(index.keys, doc! { "sandbox_id": 1, "seq": 1 });
        assert_eq!(index.options.unwrap().unique, Some(true));
        let id = SandboxId("sbx_test".into());
        let event = |seq| SandboxEvent {
            sandbox_id: id.clone(),
            seq,
            appended_at: "2026-09-05T00:00:00Z".into(),
            kind: SandboxEventKind::Created,
        };
        assert!(verify_contiguous(0, 2, 2, &[event(1), event(2)]).is_ok());
        assert_eq!(
            verify_contiguous(0, 2, 2, &[event(2)]),
            Err(SandboxStoreError::SequenceConflict)
        );
        assert_eq!(
            verify_contiguous(0, 1, 2, &[]),
            Err(SandboxStoreError::SequenceConflict)
        );
    }
}
