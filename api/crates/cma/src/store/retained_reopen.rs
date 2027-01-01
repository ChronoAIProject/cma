//! Atomic, owner-consented reopening on an already restored retained runtime.
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::{
    sandbox::{
        RetainedReopenAccepted, RetainedReopenHistory, RetainedReopenPath, RetainedReopenReceipt,
        RetainedReopenRequest, RetainedReopenSnapshot, SandboxStoreError,
    },
    SandboxId,
};
use mongodb::{bson::doc, options::ReadConcern};

use super::agent_log_integrity::IntegrityFailurePolicy;
use super::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use super::sandbox_mongo::{
    commit_transaction, is_transient, wait_for_reconciliation, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use super::sandbox_unpublished_recovery::transaction::ApplyError;
use super::sandbox_unpublished_recovery::transaction::NativeFacts;

mod load;
#[cfg(test)]
pub(in crate::store) mod mongo_fixtures;
#[cfg(test)]
mod mongo_tests;
mod suspended;
mod transaction;
use cma_core_store::sandbox_storage::reopen_receipt::RECEIPT_FIELD as FIELD;

pub(super) use cma_core_store::sandbox_storage::reopen_history::indexes as receipt_indexes;
pub(super) use history::read as read_history;

pub(super) async fn read_for_service(
    store: &MongoSandboxStore,
    id: &SandboxId,
    key: Option<&str>,
) -> Result<RetainedReopenHistory, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! { "_id": id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    read_history(
        store,
        &row,
        key,
        &mut session,
        Some(ReadConcern::snapshot()),
    )
    .await
    .map_err(ApplyError::domain)
}

// Bind the Core Store history reader to the existing application decoders and policy.
mod history {
    use super::*;
    use cma_core_store::sandbox_storage::reopen_history::{self, ReopenHistoryStore};
    use cma_core_store::sandbox_transactions::ApplyError as CoreError;
    use layer2_core::sandbox::{RetainedReopenHistory, SandboxEvent};
    use mongodb::{bson::Document, ClientSession};

    pub(super) use reopen_history::Receipt;

    fn storage(store: &MongoSandboxStore) -> ReopenHistoryStore<'_> {
        ReopenHistoryStore {
            events: &store.sandbox_events,
            resource_policies: &store.resource_policies,
            read_sandbox: crate::store::sandboxes::read_sandbox,
            read_suspended: suspended::pair,
            validate_suspended: suspended::validate_receipt,
            require_personal: suspended::require_personal,
        }
    }

    fn history_error(error: CoreError) -> ApplyError {
        match error {
            CoreError::Domain(error) => ApplyError::Domain(error),
            CoreError::Driver(error) => ApplyError::Driver(error),
        }
    }

    pub(in crate::store) async fn read(
        store: &MongoSandboxStore,
        row: &Document,
        key: Option<&str>,
        session: &mut ClientSession,
        read_concern: Option<ReadConcern>,
    ) -> Result<RetainedReopenHistory, ApplyError> {
        reopen_history::read(&storage(store), row, key, session, read_concern)
            .await
            .map_err(history_error)
    }

    pub(super) async fn read_original(
        store: &MongoSandboxStore,
        row: &Document,
        session: &mut ClientSession,
        read_concern: Option<ReadConcern>,
    ) -> Result<Option<RetainedReopenReceipt>, ApplyError> {
        reopen_history::read_original(&storage(store), row, session, read_concern)
            .await
            .map_err(history_error)
    }

    pub(super) async fn matches_event_receipt(
        store: &MongoSandboxStore,
        event: &SandboxEvent,
        receipt: Receipt,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        reopen_history::matches_event_receipt(&store.sandbox_events, event, receipt, session).await
    }
}

pub(super) use suspended::{admit_suspended, replay};

pub(super) async fn snapshot_in_transaction(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut mongodb::ClientSession,
    facts: &NativeFacts,
    path: RetainedReopenPath,
    policy: IntegrityFailurePolicy,
) -> Result<(RetainedReopenSnapshot, u64), ApplyError> {
    match path {
        RetainedReopenPath::Idle => {
            load::snapshot_with_sources(store, id, session, Some(facts), policy).await
        }
        RetainedReopenPath::Suspended => {
            load::suspended_snapshot(store, id, session, facts, policy).await
        }
    }
}

pub(super) async fn snapshot(
    store: &MongoSandboxStore,
    id: &SandboxId,
    path: RetainedReopenPath,
    policy: IntegrityFailurePolicy,
) -> Result<RetainedReopenSnapshot, SandboxStoreError> {
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(unavailable)?;
    let result = scope.retained_reopen_view(store, id, path, policy).await;
    let _ = scope.release().abort_guarded().await;
    result
        .map(|(snapshot, _)| snapshot)
        .map_err(ApplyError::domain)
}

pub(super) async fn receipt(
    store: &MongoSandboxStore,
    id: &SandboxId,
) -> Result<Option<RetainedReopenReceipt>, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! { "_id": id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    history::read_original(store, &row, &mut session, Some(ReadConcern::snapshot()))
        .await
        .map_err(ApplyError::domain)
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    request: RetainedReopenRequest,
) -> Result<RetainedReopenAccepted, SandboxStoreError> {
    request.proof.validate(&request.snapshot)?;
    let credit = store
        .fresh_runtime_credit(&request.snapshot.retained.sandbox.owner)
        .await
        .ok()
        .flatten();
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let applied =
            match transaction::apply_with_credit(store, &request, credit.as_ref(), scope).await {
                Ok(applied) => applied,
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    continue;
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error.domain());
                }
            };
        // An exact replay needs no write or event and was read at majority.
        let transaction::Applied::Commit {
            receipt,
            event,
            repeat,
        } = applied
        else {
            let transaction::Applied::Replay(accepted) = applied else {
                unreachable!()
            };
            let _ = session.abort_guarded().await;
            return Ok(accepted);
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(receipt.accepted),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) => {
                let time = session.operation_time().ok_or_else(|| {
                    unavailable(format!("recovery commit time unavailable: {error}"))
                })?;
                let store = store.clone();
                return wait_for_reconciliation("retained reopening commit", async move {
                    transaction::reconcile(&store, &receipt, &event, time, repeat).await?;
                    Ok(receipt.accepted)
                })
                .await
                .map_err(unavailable)?;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(unavailable(
        "retained reopening transaction retries exhausted",
    ))
}

fn domain(message: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(message))
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
