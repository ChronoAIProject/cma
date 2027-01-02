//! Complete Mongo runtime authority and atomic recovery from runtime loss.

use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError, MemberPermit};
use crate::store::transaction_terminal::{
    run_admitted_until_settled, AdmittedTransaction, GuardedTerminal as _,
};
use cma_core_store::sandbox_storage::startup_containment;
use futures_util::future::BoxFuture;
#[cfg(test)]
use futures_util::TryStreamExt;
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    validate_sandbox_runtime_loss_request, Page, PageRequest, ReconciliationHomeReservation,
    ReconciliationSandbox, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
    SandboxRuntimeLossRequest, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::doc;
use mongodb::error::{ErrorKind, WriteFailure};
use sha2::{Digest, Sha256};

use self::reconciliation::{authority_page, shard_filter};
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
#[cfg(test)]
mod mongo_integration_tests;
mod reconciliation;
mod telemetry;
mod transaction;

pub(super) const RUNTIME_LOSS_IMAGE: &str = "runtime_loss_image";

impl MongoSandboxStore {
    /// A malformed reservation is held during startup containment, never reclaimed.
    pub(in crate::store) fn hold_corrupt_reservation(
        &self,
        collection: &mongodb::Collection<mongodb::bson::Document>,
        id: &layer2_core::SandboxId,
        error: &SandboxStoreError,
    ) -> bool {
        startup_containment::hold_corrupt_reservation(
            self.startup_document_containment,
            error,
            || {
                super::schema::log_held_document(
                    collection.name(),
                    Some(&mongodb::bson::Bson::String(id.to_string())),
                )
            },
        )
    }

    async fn legacy_warm_residue(
        &self,
        id: &layer2_core::SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        startup_containment::legacy_warm_residue(&self.warm_sandboxes, id).await
    }
}

/// Build suspended reopening settlement in its own frame and move it to the
/// heap before the admission transaction polls it. Boxing inside that async
/// caller would still reserve the construction temporary on its stack.
pub(super) fn settle_reopen_agents<'a, 's: 'a>(
    store: &'a MongoSandboxStore,
    sandbox: &'a Sandbox,
    agents: &'a [layer2_core::sandbox::Agent],
    changes: &'a [layer2_core::sandbox::store::SandboxRuntimeLossAgentMutation],
    request: &'a SandboxRuntimeLossRequest,
    scope: TransactionScope<'s>,
) -> BoxFuture<
    'a,
    Result<&'s mut mongodb::ClientSession, super::agent_log_integrity::TransactionLogError>,
> {
    Box::pin(agents::settle_reopen_agents(
        store, sandbox, agents, changes, request, scope,
    ))
}

/// Settlement validates retained legacy Agent logs within that transaction.
/// Allocate the scan before settlement polls it; other callers are unchanged.
fn validate_settled_agents<'a>(
    store: &'a MongoSandboxStore,
    agents: Vec<layer2_core::sandbox::Agent>,
    session: &'a mut mongodb::ClientSession,
) -> BoxFuture<'a, Result<Vec<(layer2_core::sandbox::Agent, agents::Source)>, ApplyError>> {
    Box::pin(agents::validate_agents(store, agents, session))
}

pub(super) async fn runtime_loss_image(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) -> Result<Option<String>, SandboxStoreError> {
    let Some(operation) = sandbox
        .in_flight_operation()
        .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
    else {
        return Ok(None);
    };
    let row = store.sandboxes.find_one(doc! {
            "_id": sandbox.id.as_str(),
            "revision": super::sandbox_mongo::signed(sandbox.revision, "runtime-loss Sandbox revision").map_err(|_| SandboxStoreError::Conflict)?,
            "op_lease.op_id": &operation.op_id,
            "op_lease.op_kind": "revive_sandbox",
            "op_lease.op_fence": super::sandbox_mongo::signed(operation.op_fence, "runtime-loss Sandbox fence").map_err(|_| SandboxStoreError::Conflict)?,
            "op_lease.phase": super::sandbox_mongo::record_bson(&operation.phase).map_err(SandboxStoreError::Corrupt)?,
        })
        .projection(doc! {RUNTIME_LOSS_IMAGE: 1})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let Some(evidence) = row.get_document(RUNTIME_LOSS_IMAGE).ok() else {
        return Ok(None);
    };
    if evidence.get_str("operation_id").ok() != Some(operation.op_id.as_str()) {
        return Ok(None);
    }
    Ok(evidence.get_str("image").ok().map(str::to_owned))
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for MongoSandboxStore {
    async fn recover_lost_revive(
        &self,
        sandbox: &Sandbox,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        self.admit_after_lost_revive(sandbox, scope).await
    }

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
            Ok(None) if self.startup_document_containment => {
                if self.legacy_warm_residue(id).await? {
                    Ok(ReconciliationHomeReservation::Held)
                } else {
                    Ok(ReconciliationHomeReservation::Missing)
                }
            }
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
        self.legacy_warm_residue(&layer2_core::SandboxId(request.sandbox_id.clone()))
            .await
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
        self.legacy_warm_residue(id).await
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
        page: &ScopedCursor<PageRequest>,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        if !scope.accepts_cursor(page) {
            return Err(SandboxStoreError::Conflict);
        }
        let page = &page.after;
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        }
        authority_page(self, shard_filter(scope), page, true).await
    }

    async fn sandbox_maintenance_candidates_in(
        &self,
        scope: &WorkScope<'_>,
        page: &ScopedCursor<PageRequest>,
    ) -> Result<Page<layer2_core::SandboxId>, SandboxStoreError> {
        if !scope.accepts_cursor(page) {
            return Err(SandboxStoreError::Conflict);
        }
        let page = &page.after;
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        }
        let mut filter = shard_filter(scope);
        filter.insert("status", doc! { "$in": ["active", "paused"] });
        let page = authority_page(self, filter, page, true).await?;
        Ok(Page {
            items: page.items.into_iter().map(|sandbox| sandbox.id).collect(),
            next: page.next,
        })
    }

    async fn claim_global_reconciliation(
        &self,
        deployment: &str,
        scope: &WorkScope<'_>,
    ) -> Result<Option<u64>, SandboxStoreError> {
        reconciliation::claim_global(self, deployment, scope).await
    }

    async fn has_due_sandbox_operation(
        &self,
        scope: &WorkScope<'_>,
        id: &layer2_core::SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        if scope.buckets.binary_search(&shard).is_err() {
            return Ok(false);
        }
        self.read_admitted_sandbox_operation(id, shard)
            .await
            .map(|context| context.is_some())
    }

    fn wake_sandbox_executor(&self) {
        self.sandbox_admitted.notify_one();
    }

    async fn confirm_global_reconciliation(
        &self,
        deployment: &str,
        scope: &WorkScope<'_>,
        fence: u64,
    ) -> Result<bool, SandboxStoreError> {
        reconciliation::confirm_global(self, deployment, scope, fence).await
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        validate_sandbox_runtime_loss_request(&request)?;
        recover(self, request, None, None).await
    }
}

const REGISTERED_PRECOMMIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

enum LossTransaction {
    PrepareDeadline,
    Observed(SandboxRuntimeLossOutcome),
    Commit(Box<transaction::RecoveryReceipt>, CommitOutcome),
}

async fn recover(
    store: &MongoSandboxStore,
    request: SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    member: Option<&WorkScope<'_>>,
) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::task::yield_now().await;
        }
        // The snapshot will write the member fence before commit. Enter the same
        // admission lane as renewals before taking that snapshot.
        let (mut session, admission) = match store
            .open_admitted_session(
                member.map(|scope| scope.member_instance_id),
                store_deadline(),
                "runtime_loss",
            )
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                last_transient = Some(error.to_string());
                continue;
            }
            Err(error) => return Err(error.into_store()),
        };
        // Keep cancellation cleanup armed even when the member admission switch is off.
        let admission = admission.or_else(|| {
            member.map(|_| AdmittedTransaction::with_permit(None::<MemberPermit>, &session))
        });
        let result = run_admitted_until_settled(
            admission,
            || async {
                let prepare = prepare_loss(store, &request, retirement, member, &mut session);
                let prepared = if member.is_some() {
                    let deadline = tokio::time::Instant::now() + REGISTERED_PRECOMMIT_TIMEOUT;
                    match tokio::time::timeout_at(deadline, prepare).await {
                        Ok(result) if tokio::time::Instant::now() < deadline => result,
                        _ => return Ok(LossTransaction::PrepareDeadline),
                    }
                } else {
                    prepare.await
                };
                match prepared {
                    Ok(RecoveryApplication::Persist(receipt)) => {
                        let mut phase = telemetry::Phase::new("commit");
                        let commit = commit_transaction(&mut session).await;
                        phase.finish(matches!(&commit, CommitOutcome::Committed));
                        Ok(LossTransaction::Commit(receipt, commit))
                    }
                    Ok(RecoveryApplication::Complete(outcome)) => {
                        let _ = session.abort_guarded().await;
                        Ok(LossTransaction::Observed(outcome))
                    }
                    Err(error) => {
                        let _ = session.abort_guarded().await;
                        Err(error)
                    }
                }
            },
            |result| !matches!(result, Ok(LossTransaction::PrepareDeadline)),
        )
        .await;
        let (receipt, commit) = match result {
            Ok(LossTransaction::PrepareDeadline) => {
                return Err(SandboxStoreError::Unavailable(
                    "runtime-loss transaction preparation deadline exceeded".into(),
                ))
            }
            Ok(LossTransaction::Commit(receipt, commit)) => (receipt, commit),
            Ok(LossTransaction::Observed(outcome)) => return Ok(outcome),
            Err(ApplyError::Domain(error)) => return Err(error),
            Err(ApplyError::Driver(error)) if is_transient(&error) => {
                last_transient = Some(error.to_string());
                continue;
            }
            Err(ApplyError::Driver(error)) => {
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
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

async fn prepare_loss(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    member: Option<&WorkScope<'_>>,
    session: &mut mongodb::ClientSession,
) -> Result<RecoveryApplication, ApplyError> {
    let result = apply_attempt(store, request, retirement, session).await;
    if let Err(ApplyError::Driver(error)) = &result {
        let write_conflict = match error.kind.as_ref() {
            ErrorKind::Command(error) => error.code == 112,
            ErrorKind::Write(WriteFailure::WriteError(error)) => error.code == 112,
            _ => false,
        };
        if retirement.is_none() && write_conflict && is_transient(error) {
            tracing::debug!(
                target: "cma::agent_manager::writer_publication",
                parent: None,
                sandbox_sha256 = %format_args!("{:x}", Sha256::digest(request.sandbox_id.as_str().as_bytes())),
                operation = "runtime_loss",
                failure = "known_aborted_cas",
                "Runtime loss transaction aborted before rebuilding recovery"
            );
        }
    }
    let application = result?;
    if let (Some(scope), RecoveryApplication::Persist(_)) = (member, &application) {
        transaction::confirm_loss_member(store, scope, &request.sandbox_id, session).await?;
    }
    Ok(application)
}

/// The format hint selects a transaction entry, never proof or adoption.
/// A conversion racing the legacy entry is rejected by its source validator.
async fn apply_attempt(
    store: &MongoSandboxStore,
    request: &SandboxRuntimeLossRequest,
    retirement: Option<&RetirementAction>,
    session: &mut mongodb::ClientSession,
) -> Result<RecoveryApplication, ApplyError> {
    if sandbox_uses_segments(store.logs(), &request.sandbox_id).await? {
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
    pub(crate) fn with_runtime_loss_bounded_proof(mut self, enabled: bool) -> Self {
        self.runtime_loss_bounded_proof_enabled = enabled;
        self
    }
}
