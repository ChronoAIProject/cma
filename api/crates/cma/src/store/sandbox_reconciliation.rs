//! Complete Mongo runtime authority and atomic recovery from runtime loss.

use crate::store::transaction_terminal::GuardedTerminal as _;
use futures_util::TryStreamExt;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::{
    validate_sandbox_runtime_loss_request, Page, PageRequest, ReconciliationHomeReservation,
    ReconciliationSandbox, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
    SandboxRuntimeLossRequest, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Document};
use mongodb::error::{ErrorKind, WriteFailure};
use sha2::{Digest, Sha256};

use super::native_retirement_action::RetirementAction;
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::read_sandbox;
use super::{
    agent_capacity_recovery::source::sandbox_uses_segments,
    agent_log_segments::transaction_scope::TransactionScope,
};
use transaction::{apply, ApplyError, RecoveryApplication};

mod agents;
pub(super) use agents::settle_reopen_agents;
#[cfg(test)]
mod mongo_integration_tests;
mod reconciliation;
mod telemetry;
mod transaction;

pub(super) const RUNTIME_LOSS_IMAGE: &str = "runtime_loss_image";

pub(super) async fn runtime_loss_image(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) -> Result<Option<String>, SandboxStoreError> {
    let Some(operation) = &sandbox.lifecycle.operation else {
        return Ok(None);
    };
    let row = store.sandboxes.find_one(doc! {
            "_id": sandbox.id.as_str(),
            "revision": super::sandbox_mongo::signed(sandbox.revision, "runtime-loss Sandbox revision").map_err(|_| SandboxStoreError::Conflict)?,
        })
        .projection(doc! {RUNTIME_LOSS_IMAGE: 1})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let Some(evidence) = row.get_document(RUNTIME_LOSS_IMAGE).ok() else {
        return Ok(None);
    };
    if evidence.get_str("operation_id").ok() != Some(operation.authority().operation_id.as_str()) {
        return Ok(None);
    }
    Ok(evidence.get_str("image").ok().map(str::to_owned))
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for MongoSandboxStore {
    async fn reconciliation_sandbox(
        &self,
        id: &layer2_core::SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if self.startup_document_containment {
            let Some(row) = row else {
                return Ok(ReconciliationSandbox::Missing);
            };
            return super::sandbox_quarantine::retained(&self.sandboxes, row)
                .await
                .map(|sandbox| match sandbox {
                    Some(sandbox) => ReconciliationSandbox::Present(Box::new(sandbox)),
                    None => ReconciliationSandbox::Quarantined,
                })
                .map_err(SandboxStoreError::Unavailable);
        }
        match row.as_ref() {
            None => Ok(ReconciliationSandbox::Missing),
            Some(row) if super::sandbox_quarantine::contains(row) => {
                Ok(ReconciliationSandbox::Quarantined)
            }
            Some(row) => {
                read_sandbox(row).map(|sandbox| ReconciliationSandbox::Present(Box::new(sandbox)))
            }
        }
    }

    async fn unowned_home_reservation(
        &self,
        id: &layer2_core::SandboxId,
    ) -> Result<ReconciliationHomeReservation, SandboxStoreError> {
        match self.native_prepared_home_reservation(id).await {
            Ok(Some(home)) => Ok(ReconciliationHomeReservation::Present(Box::new(home))),
            Ok(None) if self.startup_document_containment => match self.warm_sandbox(id).await {
                Ok(_) => Ok(ReconciliationHomeReservation::Missing),
                Err(error) if self.hold_corrupt_reservation(&self.warm_sandboxes, id, &error) => {
                    Ok(ReconciliationHomeReservation::Held)
                }
                Err(error) => Err(error),
            },
            Ok(None) => Ok(ReconciliationHomeReservation::Missing),
            Err(error) if self.hold_corrupt_reservation(&self.native_prepared, id, &error) => {
                Ok(ReconciliationHomeReservation::Held)
            }
            Err(error) => Err(error),
        }
    }

    async fn unowned_home_authority(
        &self,
        request: &layer3_adapter::HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        if self.native_prepared_home_authority(request).await? {
            return Ok(true);
        }
        // A retained Channel home stays held even when its canonical home or
        // root row was lost. Raw marker presence is a hold, not ownership proof.
        let sandbox = self
            .sandboxes
            .find_one(doc! { "_id": &request.sandbox_id })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if sandbox
            .as_ref()
            .is_some_and(super::sandbox_quarantine::contains)
            || super::channel_storage_retention::required(
                &self.client.database(&self.sandboxes.namespace().db),
                &request.sandbox_id,
                sandbox.as_ref(),
                None,
            )
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            return Ok(true);
        }
        let id = layer2_core::SandboxId(request.sandbox_id.clone());
        let reservation = match self.warm_sandbox(&id).await {
            Ok(Some(reservation)) => reservation,
            Ok(None) => return Ok(false),
            Err(error) if self.hold_corrupt_reservation(&self.warm_sandboxes, &id, &error) => {
                return Ok(true)
            }
            Err(error) => return Err(error),
        };
        reservation.validate()?;
        Ok(reservation.state.owns_runtime()
            && reservation
                .home
                .as_ref()
                .is_some_and(|home| !home.released && home.request == *request))
    }

    async fn unowned_runtime_authority(
        &self,
        id: &layer2_core::SandboxId,
        generation: u64,
        runtime_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        if self
            .native_prepared_runtime_authority(id, generation, runtime_id)
            .await?
        {
            return Ok(true);
        }
        if self
            .sandboxes
            .find_one(doc! {
                "_id": id.as_str(),
                (super::sandbox_quarantine::FIELD): {"$exists": true},
            })
            .projection(doc! {"_id": 1})
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .is_some()
        {
            return Ok(true);
        }
        let reservation = match self.warm_sandbox(id).await {
            Ok(Some(reservation)) => reservation,
            Ok(None) => return Ok(false),
            Err(error) if self.hold_corrupt_reservation(&self.warm_sandboxes, id, &error) => {
                return Ok(true)
            }
            Err(error) => return Err(error),
        };
        Ok(reservation.state.owns_runtime()
            && generation == 1
            && reservation
                .runtime
                .as_ref()
                .is_none_or(|binding| binding.runtime_id == runtime_id))
    }

    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        authority_page(self, doc! {}, page, false).await
    }

    async fn sandbox_runtime_authority_in(
        &self,
        scope: &WorkScope<'_>,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        }
        let buckets: Vec<_> = scope.buckets.iter().copied().map(i32::from).collect();
        authority_page(self, doc! { "shard_id": { "$in": buckets } }, page, true).await
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        validate_sandbox_runtime_loss_request(&request)?;
        recover(self, request, None, false).await
    }

    async fn recover_startup_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        validate_sandbox_runtime_loss_request(&request)?;
        recover(self, request, None, self.startup_document_containment).await
    }
}

async fn authority_page(
    store: &MongoSandboxStore,
    mut filter: Document,
    page: &PageRequest,
    scoped: bool,
) -> Result<Page<Sandbox>, SandboxStoreError> {
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    let mut cursor = store
        .sandboxes
        .find(super::sandbox_quarantine::exclude(
            crate::store::work_schema::query(filter),
        ))
        .sort(doc! { "_id": 1 })
        .limit(if store.startup_document_containment {
            0
        } else {
            i64::from(page.limit) + 1
        })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let mut items = Vec::new();
    while let Some(document) = cursor
        .try_next()
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    {
        if scoped {
            let id = document.get_str("_id").ok();
            let bucket = match document.get("shard_id") {
                Some(mongodb::bson::Bson::Int32(value)) => u64::try_from(*value).ok(),
                Some(mongodb::bson::Bson::Int64(value)) => u64::try_from(*value).ok(),
                _ => None,
            };
            if id.map(|id| u64::from(layer2_core::sandbox_shard_id(id))) != bucket
                || bucket.is_none()
            {
                return Err(SandboxStoreError::Corrupt(
                    "stored Sandbox shard disagrees with its identity".into(),
                ));
            }
        }
        if store.startup_document_containment {
            if let Some(sandbox) = super::sandbox_quarantine::retained(&store.sandboxes, document)
                .await
                .map_err(SandboxStoreError::Unavailable)?
            {
                items.push(sandbox);
                if items.len() > usize::from(page.limit) {
                    break;
                }
            }
        } else {
            items.push(read_sandbox(&document)?);
        }
    }
    let has_more = items.len() > usize::from(page.limit);
    if has_more {
        items.pop();
    }
    let next = has_more.then(|| {
        items
            .last()
            .expect("bounded runtime authority page has a last item")
            .id
            .to_string()
    });
    Ok(Page { items, next })
}

async fn recover(
    store: &MongoSandboxStore,
    request: SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    contain_event_gap: bool,
) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::task::yield_now().await;
        }
        let mut session = match store.client.start_session().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) => {
                last_transient = Some(error.to_string());
                continue;
            }
            Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
        };
        let receipt = match apply_attempt(store, &request, retirement, &mut session).await {
            Ok(RecoveryApplication::Complete(outcome)) => {
                let _ = session.abort_guarded().await;
                return Ok(outcome);
            }
            Ok(RecoveryApplication::Persist(receipt)) => receipt,
            Err(ApplyError::EventSequenceConflict) => {
                let aborted = session.abort_guarded().await;
                if !contain_event_gap {
                    return Err(SandboxStoreError::SequenceConflict);
                }
                aborted.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                if super::sandbox_quarantine::event_gap(store, &request).await? {
                    return Err(SandboxStoreError::Corrupt(
                        "Sandbox event history is quarantined".into(),
                    ));
                }
                return Err(SandboxStoreError::Conflict);
            }
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(ApplyError::Driver(error)) if is_transient(&error) => {
                let _ = session.abort_guarded().await;
                let write_conflict = match error.kind.as_ref() {
                    ErrorKind::Command(error) => error.code == 112,
                    ErrorKind::Write(WriteFailure::WriteError(error)) => error.code == 112,
                    _ => false,
                };
                if write_conflict && retirement.is_none() {
                    tracing::debug!(
                        target: "cma::agent_manager::writer_publication",
                        parent: None,
                        sandbox_sha256 = %format_args!("{:x}", Sha256::digest(request.sandbox_id.as_str().as_bytes())),
                        operation = "runtime_loss",
                        failure = "known_aborted_cas",
                        "Runtime loss transaction aborted before rebuilding recovery"
                    );
                }
                last_transient = Some(error.to_string());
                continue;
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
        };
        let commit = {
            let mut phase = telemetry::Phase::new("commit");
            let result = commit_transaction(&mut session).await;
            phase.finish(matches!(&result, CommitOutcome::Committed));
            result
        };
        match commit {
            CommitOutcome::Committed => return Ok(receipt.outcome),
            CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
            CommitOutcome::Unknown(error) => {
                let snapshot_time = session.operation_time().ok_or_else(|| {
                    SandboxStoreError::Unavailable(format!(
                        "runtime-loss commit remained unknown without an operation time: {error}"
                    ))
                })?;
                let commit_error = error.to_string();
                let unresolved = commit_error.clone();
                let store = store.clone();
                return wait_for_reconciliation("runtime-loss recovery commit", async move {
                    if reconciliation::reconcile(&store, &receipt, snapshot_time).await? {
                        Ok(receipt.outcome)
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "runtime-loss recovery commit remained unknown: {unresolved}"
                        )))
                    }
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
        "runtime-loss recovery exhausted its retry budget: {}",
        last_transient.unwrap_or_else(|| "no driver result".into())
    )))
}

/// The format hint selects a transaction entry, never proof or adoption.
/// A conversion racing the legacy entry is rejected by its source validator.
async fn apply_attempt(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    session: &mut mongodb::ClientSession,
) -> Result<RecoveryApplication, ApplyError> {
    if sandbox_uses_segments(store, &request.sandbox_id).await? {
        let scope = TransactionScope::start(session)
            .await
            .map_err(ApplyError::Driver)?;
        transaction::apply_scoped(store, request, retirement, scope).await
    } else {
        start_transaction(session)
            .await
            .map_err(ApplyError::Driver)?;
        apply(store, request, retirement, session).await
    }
}

impl MongoSandboxStore {
    pub(crate) async fn settle_retirement_action(
        &self,
        request: SandboxRuntimeLossRequest,
        action: &RetirementAction,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        validate_sandbox_runtime_loss_request(&request)?;
        recover(self, request, Some(action), false).await
    }

    pub(crate) fn with_runtime_loss_bounded_proof(mut self, enabled: bool) -> Self {
        self.runtime_loss_bounded_proof_enabled = enabled;
        self
    }
}
