//! Cross-collection transactions required by the sandbox store contract.
use super::agents::{agent_document, read_agent};
use super::sandbox_events::{
    append_in_transaction, event_document, reconcile_event_with_snapshot_session,
    TransactionEventError,
};
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, start_transaction, unsigned,
    wait_for_reconciliation, CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
    TRANSACTION_ATTEMPTS,
};
use super::sandboxes::{read_sandbox, sandbox_origin_fields, sandbox_replacement_fields};
use super::workspaces::{read_workspace, workspace_replacement_fields};
use super::worktrees::{read_worktree, worktree_document};
use crate::sandbox::native_retire::{RetirementOutcome, RetirementReceipt};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction, SandboxTransactionStore};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, Workspace, WorkspaceStatus};
use mongodb::bson::{doc, Timestamp};
use mongodb::options::ReadConcern;

pub(in crate::store) mod atomic_retire;
pub(in crate::store) mod atomic_update;
mod channel_reuse;
mod command_revival;
mod commit;
mod launch_repair_receipt;
mod readback;
pub(in crate::store) mod repository_failure;
use readback::reconcile;
mod sandbox_save;
pub(in crate::store) use sandbox_save::operation_phase::MongoSandboxPhases;
mod validation;
mod workspace_ready;
pub(in crate::store) use commit::operation_completion::SandboxTerminalWrite;
pub(in crate::store) use commit::settled_revive_mint;
use validation::validate_transaction;

impl MongoSandboxStore {
    async fn put_launch_repair_mint_guard(
        &self,
        session: &mut mongodb::ClientSession,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<crate::store::outbox_debts::GuardRef>, ApplyError> {
        use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin, WriterError};
        use layer2_core::sandbox::lifecycle::ActiveOpLease;
        if !sandbox.credential.source.is_managed() {
            return Ok(None);
        }
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        let lease = sandbox.operation_lease().ok_or_else(conflict)?;
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
        };
        let mint = lease
            .effect_keys(sandbox.id.as_str())
            .credential_issuance_key();
        let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let admitted_at = lease.lease_until_ms - duration;
        match self
            .outbox_debts()
            .put_guard(session, &origin, &mint, admitted_at)
            .await
        {
            Ok(guard) => Ok(Some(guard)),
            Err(WriterError::Mongo(error)) => Err(ApplyError::Driver(error)),
            Err(error) => Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                error.to_string(),
            ))),
        }
    }

    pub(crate) async fn confirm_unbound_cold_create(
        &self,
        operation: &crate::sandbox::worker::fenced_timeout::OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

        let QuiescenceTarget::Allocation {
            allocation_id,
            claim: None,
            controller: None,
        } = &operation.quiescence_target
        else {
            return Ok(false);
        };
        if operation.lease.op_kind != MajorOpKind::ProvisionSandbox
            || operation.lease.phase != OpExecPhase::Executing
            || operation.lease.op_id.is_empty()
            || operation.lease.originating_fence() == 0
            || operation.lease.originating_fence() > operation.lease.op_fence
            || operation.runtime_generation == 0
            || *allocation_id
                != layer2_core::DeterministicKeyTree::runtime_allocation_name(
                    operation.sandbox_id.as_str(),
                )
        {
            return Ok(false);
        }
        let authority = crate::store::work_schema::sandbox_phase_filter(
            "provisioning",
            operation,
            OpExecPhase::Executing,
            true,
        )?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "$and": [
                authority,
                { "$expr": { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] } },
            ] })
            .projection(doc! { "op_create_allocation_dispatch": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(false);
        };
        let Some(marker) = row.get("op_create_allocation_dispatch") else {
            return Ok(true);
        };
        let expected = doc! {
            "op_id": &operation.lease.op_id,
            "origin_fence": signed(operation.lease.originating_fence(), "origin_fence")
                .map_err(SandboxStoreError::Corrupt)?,
            "allocation_id": allocation_id,
            "runtime_generation": signed(operation.runtime_generation, "runtime_generation")
                .map_err(SandboxStoreError::Corrupt)?,
        };
        if marker.as_document() != Some(&expected) {
            return Err(SandboxStoreError::Corrupt(
                "create allocation dispatch identity changed".into(),
            ));
        }
        Ok(false)
    }
}

#[derive(Debug)]
pub(crate) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReviveIssuanceDisposition {
    NoDispatch,
    Accepted {
        provider_identity: String,
        provider_key_id: String,
    },
    Unknown {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
}

impl From<TransitionOutcome> for Confirmed<()> {
    fn from(outcome: TransitionOutcome) -> Self {
        match outcome {
            TransitionOutcome::Applied => Self::Applied(()),
            TransitionOutcome::StaleFence => Self::StaleFence,
            TransitionOutcome::Superseded => Self::Superseded,
        }
    }
}

mod operation_renewal {
    use super::sandbox_save::operation_phase::{guarded_error, unavailable, MongoSandboxPhases};
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
    use crate::store::transaction_terminal::GuardedTerminal;
    use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};

    impl MongoSandboxPhases<'_> {
        pub(crate) async fn renew_operation_lease(
            &self,
            ctx: &OperationContext,
            now_ms: i64,
        ) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let result = self.renew_in_session(ctx, now_ms, &mut session).await;
            let Ok(Confirmed::Applied(renewed)) = result else {
                session.abort_guarded().await.map_err(unavailable)?;
                return result;
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(renewed)),
                CommitOutcome::Unknown(error) => {
                    let mut receipt = ctx.clone();
                    receipt.lease = renewed.clone();
                    let mut predicate = self.filters(&receipt, renewed.phase, true)?;
                    predicate.insert("op_lease.lease_until_ms", renewed.lease_until_ms);
                    self.store
                        .read_sandbox_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(renewed))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            }
        }

        async fn renew_in_session(
            &self,
            ctx: &OperationContext,
            now_ms: i64,
            session: &mut mongodb::ClientSession,
        ) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
            let collection = &self.store.sandboxes;
            match check_fence(collection, session, ctx.resource_id(), ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let Some(mut renewed) = ctx.lease.renew(now_ms) else {
                return Ok(Confirmed::Superseded);
            };
            let mut predicate = self.filters(ctx, renewed.phase, true)?;
            predicate.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
            let mutation = doc! { "$set": { "op_lease.lease_until_ms": renewed.lease_until_ms } };
            let mut outcome = self
                .write_phase_where(ctx, session, predicate, mutation.clone())
                .await?;
            if outcome == Confirmed::Superseded && renewed.phase == OpExecPhase::Executing {
                // A concurrent R1 can preserve the lease while advancing its phase.
                let mut rollback = self.filters(ctx, OpExecPhase::FencingRollback, true)?;
                rollback.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
                outcome = self
                    .write_phase_where(ctx, session, rollback, mutation)
                    .await?;
                renewed.phase = OpExecPhase::FencingRollback;
            }
            Ok(match outcome {
                Confirmed::Applied(()) => Confirmed::Applied(renewed),
                Confirmed::Replayed(()) => Confirmed::Replayed(renewed),
                Confirmed::StaleFence => Confirmed::StaleFence,
                Confirmed::Superseded => Confirmed::Superseded,
            })
        }
    }
}

pub(super) async fn save_reviewed_retirement(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    expected_revision: u64,
    sandbox: &layer2_core::sandbox::Sandbox,
    at: &str,
    event: &SandboxEventKind,
) -> Result<SandboxEvent, ApplyError> {
    crate::store::work_publication::fence_transaction(store, session)
        .await
        .map_err(|error| match error {
            crate::store::work_publication::FenceError::Domain(error) => ApplyError::Domain(error),
            crate::store::work_publication::FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    match sandbox_save::apply(
        store,
        session,
        (None, None),
        expected_revision,
        sandbox,
        at,
        event,
    )
    .await?
    {
        Receipt::SaveSandbox(event, None, None) => Ok(event),
        _ => Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "reviewed retirement did not produce a Sandbox event",
        ))),
    }
}
enum Receipt {
    Create(SandboxEvent),
    SaveSandbox(
        SandboxEvent,
        Option<command_revival::Receipt>,
        Option<launch_repair_receipt::LaunchRepairReceipt>,
    ),
    SaveWorkspace(SandboxEvent, Option<RetirementOutcome>),
}

impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

async fn apply_transaction(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'_>,
    transaction: &SandboxTransaction,
) -> Result<Receipt, ApplyError> {
    scope
        .fence_ordinary_work(store)
        .await
        .map_err(|error| match error {
            crate::store::work_publication::FenceError::Domain(error) => ApplyError::Domain(error),
            crate::store::work_publication::FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    match transaction {
        SandboxTransaction::CreateWorktreeAndAgent {
            worktree,
            agent,
            event_at,
            event,
        } => {
            let session = scope.release();
            store
                .worktrees
                .insert_one(worktree_document(worktree).map_err(ApplyError::Domain)?)
                .session(&mut *session)
                .await
                .map_err(classify_write)?;
            store
                .agents
                .insert_one(agent_document(agent).map_err(ApplyError::Domain)?)
                .session(&mut *session)
                .await
                .map_err(classify_write)?;
            let event = append_in_transaction(
                store,
                session,
                &worktree.sandbox_id,
                event_at.clone(),
                event.clone(),
            )
            .await?;
            Ok(Receipt::Create(event))
        }
        SandboxTransaction::SaveSandboxAndAppend {
            command_revival,
            released_runtime,
            expected_revision,
            sandbox,
            event_at,
            event,
        } => {
            let session = scope.release();
            sandbox_save::apply(
                store,
                session,
                (command_revival.as_deref(), released_runtime.as_ref()),
                *expected_revision,
                sandbox,
                event_at,
                event,
            )
            .await
        }
        SandboxTransaction::SaveWorkspaceAndAppend {
            repository_runtime,
            expected_revision,
            workspace,
            event_at,
            event,
        } => {
            let (current, event) = scope
                .stage_workspace_aggregate(store, *expected_revision, workspace, event_at, event)
                .await?;
            let retirement = if let Some(runtime) = repository_runtime {
                repository_failure::settle(
                    store, &mut scope, &current, workspace, runtime, event_at,
                )
                .await?
            } else {
                None
            };
            Ok(Receipt::SaveWorkspace(event, retirement))
        }
    }
}

pub(in crate::store) async fn stage_workspace_aggregate(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    expected_revision: u64,
    workspace: &Workspace,
    event_at: &str,
    event: &SandboxEventKind,
) -> Result<(Workspace, SandboxEvent), ApplyError> {
    let next = expected_revision
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    if workspace.revision != next {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let aggregate = store
        .workspaces
        .find_one(doc! { "_id": workspace.id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_workspace(&aggregate).map_err(ApplyError::Domain)?;
    workspace_ready::check_parent(store, session, &current, workspace).await?;
    layer2_core::sandbox::ProvisioningExecution::validate_successor(
        current.work.execution,
        workspace.work.execution,
    )
    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let advanced = store
        .workspaces
        .update_one(
            crate::store::work_schema::query(
                crate::store::work_publication::workspace(
                    doc! {
                        "_id": workspace.id.as_str(),
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "channel_reuse_cleanup_execution": { "$exists": false },
                        "owned_workspace_cleanup_admission_v1": { "$exists": false },
                        "revision": signed(expected_revision, "expected workspace revision")
                            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                    },
                    workspace.id.as_str(),
                )
                .map_err(ApplyError::Domain)?,
            ),
            crate::store::work_lease_update::replacement(
                workspace_replacement_fields(workspace).map_err(ApplyError::Domain)?,
            ),
        )
        .session(&mut *session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let event = append_in_transaction(
        store,
        session,
        &workspace.sandbox_id,
        event_at.to_owned(),
        event.clone(),
    )
    .await?;
    Ok((current, event))
}

fn classify_write(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else {
        ApplyError::Driver(error)
    }
}

fn classify_sequence_write(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::SequenceConflict)
    } else {
        ApplyError::Driver(error)
    }
}
