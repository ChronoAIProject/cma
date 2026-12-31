//! Proof-bound recovery admission; no native side effects occur in a transaction.
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::telemetry::agent_output::inherit_commands;
use cma_core_store::confirmed_write::{confirmed_write, Attempted, WriteReports};
use cma_core_store::sandbox_transactions::ApplyError as CoreApplyError;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Sandbox, SandboxUnpublishedRecoveryRequest, SandboxUnpublishedRecoverySnapshot,
};
use layer2_core::SandboxId;
use layer3_adapter::recovery_diagnostics::{Observation, Reason, Stage};

use super::sandbox_mongo::{
    commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};
use super::{
    agent_capacity_recovery::source::sandbox_uses_segments,
    agent_log_segments::transaction_scope::TransactionScope,
};
use transaction::ApplyError;

#[cfg(test)]
pub(in crate::store) mod mongo_integration_tests;
pub(in crate::store) mod transaction;

pub(super) async fn retained_snapshot(
    store: &MongoSandboxStore,
    id: &SandboxId,
) -> Result<layer2_core::sandbox::RetainedRecoverySnapshot, SandboxStoreError> {
    layer2_core::diagnostic_context::DiagnosticContext::current()
        .with_worker("recovery_assessment")
        .scope(async {
            let mut session = store.client.start_session().await.map_err(unavailable)?;
            let result = async {
                if sandbox_uses_segments(store, id).await? {
                    let scope = TransactionScope::start(&mut session)
                        .await
                        .map_err(ApplyError::Driver)?;
                    transaction::load_retained_scoped(store, id, scope).await
                } else {
                    start_transaction(&mut session)
                        .await
                        .map_err(ApplyError::Driver)?;
                    transaction::load_retained(store, id, &mut session).await
                }
            }
            .await
            .map_err(ApplyError::domain);
            let _ = session.abort_guarded().await;
            result
        })
        .await
}

pub(super) async fn snapshot(
    store: &MongoSandboxStore,
    id: &SandboxId,
) -> Result<SandboxUnpublishedRecoverySnapshot, SandboxStoreError> {
    layer2_core::diagnostic_context::DiagnosticContext::current()
        .with_worker("recovery_assessment")
        .scope(async {
            let mut session = store.client.start_session().await.map_err(unavailable)?;
            let result = load_attempt(store, id, &mut session)
                .await
                .map(|(snapshot, _)| snapshot)
                .map_err(ApplyError::domain);
            let _ = session.abort_guarded().await;
            result
        })
        .await
}

const RECOVERY_COMMIT: WriteReports = WriteReports {
    wait: "unpublished runtime recovery commit",
    untimed: |error| format!("unpublished runtime recovery commit has no operation time: {error}"),
    late: |deadline, _| deadline.into(),
    exhausted: |last| format!("unpublished runtime recovery exhausted retries: {last}"),
};

/// Commit once and record how the commit ended.
async fn observed_commit(session: &mut mongodb::ClientSession) -> CommitOutcome {
    let mut commit = Observation::new(Stage::Commit);
    commit.pending(Reason::UnknownCommit);
    let outcome = commit_transaction(session).await;
    commit.finish(match &outcome {
        CommitOutcome::Committed => Reason::Success,
        CommitOutcome::Unknown(_) => Reason::UnknownCommit,
        CommitOutcome::Retry(_) | CommitOutcome::Failed(_) => Reason::Unavailable,
    });
    outcome
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    request: SandboxUnpublishedRecoveryRequest,
) -> Result<Sandbox, SandboxStoreError> {
    request.proof.validate_for(&request.snapshot)?;
    confirmed_write(
        &store.client,
        RECOVERY_COMMIT,
        &(store, &request),
        |session, (store, request)| {
            Box::pin(async move {
                let receipt = apply_attempt(store, request, session)
                    .await
                    .map_err(CoreApplyError::from)?;
                Ok(Attempted::Written {
                    answer: receipt.sandbox.clone(),
                    record: receipt,
                })
            })
        },
        observed_commit,
        |sandbox, receipt, lost| {
            let store = store.clone();
            inherit_commands(async move {
                let mut reconciliation = Observation::new(Stage::ReconcileCommit);
                let result = transaction::reconcile(&store, &receipt, lost.time).await;
                reconciliation.finish(match &result {
                    Ok(true) => Reason::Success,
                    _ => Reason::UnresolvedCommit,
                });
                if result? {
                    Ok(sandbox)
                } else {
                    Err(unavailable(
                        "unpublished runtime recovery commit is unresolved",
                    ))
                }
            })
        },
    )
    .await
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

async fn load_attempt(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut mongodb::ClientSession,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64), ApplyError> {
    if sandbox_uses_segments(store, id).await? {
        let scope = TransactionScope::start(session)
            .await
            .map_err(ApplyError::Driver)?;
        transaction::load_scoped(store, id, scope).await
    } else {
        start_transaction(session)
            .await
            .map_err(ApplyError::Driver)?;
        transaction::load(store, id, session).await
    }
}

async fn apply_attempt(
    store: &MongoSandboxStore,
    request: &SandboxUnpublishedRecoveryRequest,
    session: &mut mongodb::ClientSession,
) -> Result<transaction::Receipt, ApplyError> {
    if sandbox_uses_segments(store, &request.snapshot.sandbox.id).await? {
        let scope = TransactionScope::start(session)
            .await
            .map_err(ApplyError::Driver)?;
        transaction::apply_scoped(store, request, scope).await
    } else {
        start_transaction(session)
            .await
            .map_err(ApplyError::Driver)?;
        transaction::apply(store, request, session).await
    }
}
