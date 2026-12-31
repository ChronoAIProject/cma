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
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use cma_core_store::sandbox_transaction_validation::validate_transaction;
pub(crate) use cma_core_store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction, SandboxTransactionStore};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, Workspace, WorkspaceStatus};
use mongodb::bson::{doc, Timestamp};
use mongodb::options::ReadConcern;

pub(in crate::store) mod atomic_retire;
pub(in crate::store) mod atomic_update;
pub(crate) mod cold_allocation_custody;
mod command_revival;
mod commit;
#[cfg(test)]
#[path = "sandbox_transactions/launch_repair_receipt_tests.rs"]
mod launch_repair_receipt;
use cma_core_store::sandbox_transactions::launch_repair_receipt::{
    GuardRead, LaunchRepairReceipt as RepairReceipt,
};
type LaunchRepairReceipt = RepairReceipt<crate::store::outbox_debts::GuardRef>;
#[cfg(test)]
#[path = "sandbox_transactions/readback/launch_repair_tests.rs"]
mod launch_repair_tests;
pub(in crate::store) mod repository_failure;
mod sandbox_save;
pub(crate) use cma_core_store::sandbox_transactions::operation_claims::{
    LostIssuance, OwnedLeaseRenewal,
};
pub(in crate::store) use cma_core_store::sandbox_transactions::phase_write::abort_attempt;
pub(in crate::store) use commit::operation_completion::SandboxTerminalWrite;
pub(in crate::store) use commit::settled_revive_mint;
pub(in crate::store) use phase_store::MongoSandboxPhases;

// formal: open — Keep cross-owner reconciliation in CMA with the existing snapshot and receipt-specific decisions.
async fn reconcile(
    store: &MongoSandboxStore,
    transaction: &SandboxTransaction,
    receipt: &Receipt,
    snapshot_time: Timestamp,
    retirement_wake: &mut Option<RetirementReceipt>,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    match (transaction, receipt) {
        (
            SandboxTransaction::CreateWorktreeAndAgent {
                worktree, agent, ..
            },
            Receipt::Create(event),
        ) => {
            let stored_worktree = store
                .worktrees
                .find_one(doc! { "_id": worktree.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_worktree)
                .transpose()?;
            let stored_agent = store
                .agents
                .find_one(doc! { "_id": agent.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_agent)
                .transpose()?;
            Ok(stored_worktree.as_ref() == Some(worktree.as_ref())
                && stored_agent.as_ref() == Some(agent.as_ref())
                && reconcile_event_with_snapshot_session(store, event, &mut session)
                    .await?
                    .is_some())
        }
        (
            SandboxTransaction::SaveSandboxAndAppend { sandbox, .. },
            Receipt::SaveSandbox(event, revival, repair),
        ) => {
            let row = store
                .sandboxes
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if let Some(repair) = repair {
                if !repair
                    .matches(
                        &mut session,
                        row.as_ref(),
                        &sandbox.credential.source,
                        |session, guard| launch_guard_read(store, session, guard),
                    )
                    .await?
                {
                    return Ok(false);
                }
            }
            let stored = row.as_ref().map(read_sandbox).transpose()?;
            Ok(
                command_revival::matches(store, &mut session, revival.as_ref()).await?
                    && crate::store::work_lease_update::sandbox_matches(stored.as_ref(), sandbox)
                    && reconcile_event_with_snapshot_session(store, event, &mut session)
                        .await?
                        .is_some(),
            )
        }
        (
            SandboxTransaction::SaveWorkspaceAndAppend { workspace, .. },
            Receipt::SaveWorkspace(event, retirement),
        ) => {
            let stored = store
                .workspaces
                .find_one(doc! { "_id": workspace.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_workspace)
                .transpose()?;
            if !crate::store::work_lease_update::workspace_matches(stored.as_ref(), workspace)
                || reconcile_event_with_snapshot_session(store, event, &mut session)
                    .await?
                    .is_none()
            {
                return Ok(false);
            }
            let Some(retirement) = retirement else {
                return Ok(true);
            };
            let receipt = retirement.receipt();
            let filter = doc! {
                "_id": receipt.sandbox_id.as_str(),
                "owner": receipt.owner.as_str(),
                "status": { "$in": ["retiring", "retired"] },
                "owner_slot_released": true,
                "retirement_seal.receipt": mongodb::bson::serialize_to_document(receipt)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            };
            let row = store
                .sandboxes
                .find_one(filter)
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let Some(row) = row else {
                return Ok(false);
            };
            if matches!(
                repository_failure::qualify_retirement_snapshot(&row, retirement.clone())?,
                RetirementOutcome::Retired { .. }
            ) {
                *retirement_wake = None;
            }
            Ok(true)
        }
        _ => Err(SandboxStoreError::Corrupt(
            "transaction receipt kind does not match its command".into(),
        )),
    }
}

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

/// Bind the phase store of Core Store to this store's records and recorders.
mod phase_store {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
    };
    use crate::telemetry::work::lifecycle::{
        record_cas, CasOutcome, CasWorker, Transaction, TransactionOutcome, TransactionPhase,
    };
    use cma_core_store::guarded::{GuardedWriteError, TransitionOutcome};
    use cma_core_store::sandbox_transactions::{
        operation_claims::ClaimStore,
        operation_phase::{MeasuredPhase, RollbackMarker, SandboxPhaseStore, SandboxPhases},
        phase_write::{PhaseWrite, TransactionMeasurement},
        phase_write_rules::MeasuredOutcome,
        receiver_incarnation::{ReceiverIncarnation, ReceiverIncarnationTarget, ReceiverStore},
    };
    use cma_core_store::CoreStore;
    use futures_util::future::BoxFuture;
    use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
    use layer2_core::sandbox::Sandbox;
    use layer3_adapter::owner_protocol::{SandboxOwnerWatermark, SandboxTransportOwner};
    use layer3_adapter::{wire::v4::RuntimeIdentity, RuntimeHandle};
    use mongodb::{bson::Document, ClientSession};

    impl TransactionMeasurement for Transaction {
        fn finish(self, outcome: MeasuredOutcome) {
            Transaction::finish(
                self,
                match outcome {
                    MeasuredOutcome::Committed => TransactionOutcome::Committed,
                    MeasuredOutcome::ConfirmedByReadback => TransactionOutcome::ConfirmedByReadback,
                    MeasuredOutcome::Refused => TransactionOutcome::Refused,
                    MeasuredOutcome::Aborted => TransactionOutcome::Aborted,
                    MeasuredOutcome::Unconfirmed => TransactionOutcome::Unconfirmed,
                },
            );
        }
    }

    impl From<TransactionOutcome> for MeasuredOutcome {
        fn from(outcome: TransactionOutcome) -> Self {
            match outcome {
                TransactionOutcome::Committed => Self::Committed,
                TransactionOutcome::ConfirmedByReadback => Self::ConfirmedByReadback,
                TransactionOutcome::Refused => Self::Refused,
                TransactionOutcome::Aborted => Self::Aborted,
                TransactionOutcome::Unconfirmed => Self::Unconfirmed,
            }
        }
    }

    impl SandboxPhaseStore for MongoSandboxStore {
        type Measurement = Transaction;

        fn core(&self) -> &CoreStore {
            self.core()
        }

        fn measure(&self, kind: MajorOpKind, phase: MeasuredPhase) -> Transaction {
            Transaction::begin(
                kind,
                match phase {
                    MeasuredPhase::Admission => TransactionPhase::Admission,
                    MeasuredPhase::Commit => TransactionPhase::Commit,
                    MeasuredPhase::Rollback => TransactionPhase::Rollback,
                },
            )
        }

        fn record_transition(&self, outcome: &Result<TransitionOutcome, GuardedWriteError>) {
            record_cas(CasWorker::Sandbox, CasOutcome::from_guarded(outcome));
        }

        fn prepare_rollback_marker(
            &self,
            row: &Document,
            ctx: &OperationContext,
            cause: RollbackCause,
        ) -> Result<Option<Sandbox>, ApplyError> {
            atomic_update::prepare_rollback_marker(row, ctx, cause)
        }

        fn replacement_fields(&self, sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
            sandbox_replacement_fields(sandbox)
        }

        fn record_saved<'a>(
            &'a self,
            session: &'a mut ClientSession,
            sandbox: &'a Sandbox,
            expected_revision: u64,
        ) -> BoxFuture<'a, Result<(), ApplyError>> {
            Box::pin(async move {
                crate::store::sandbox_usage::save::record_saved(
                    self,
                    session,
                    sandbox,
                    expected_revision,
                )
                .await
                .map_err(ApplyError::from)
            })
        }

        fn refresh_custody<'a>(
            &'a self,
            ctx: &'a OperationContext,
        ) -> BoxFuture<'a, Result<Option<OperationContext>, SandboxStoreError>> {
            Box::pin(self.refresh_incarnation_context(ctx))
        }

        fn schedule_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64) {
            self.sandbox_retry_wake
                .schedule_with_wall_clock(wake_at, ready_at_ms);
        }
    }

    impl ReceiverStore for MongoSandboxStore {
        fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
            read_sandbox(row)
        }

        fn persisted_status(kind: MajorOpKind) -> Result<SandboxStatus, SandboxStoreError> {
            crate::sandbox::worker::execution::persisted_sandbox_status(kind)
        }
    }

    impl ClaimStore for MongoSandboxStore {
        const MEMBERS: &'static str = crate::store::agent_ownership::MEMBERS;

        fn terminated_member() -> Document {
            crate::store::agent_ownership::terminated_incarnation_filter()
        }

        fn rollback_lost_issuance<'a>(
            phases: &'a SandboxPhases<'a, Self>,
            ctx: &'a OperationContext,
            session: &'a mut ClientSession,
            lost: LostIssuance,
        ) -> BoxFuture<'a, Result<Confirmed<RollbackMarker>, ApplyError>> {
            Box::pin(
                commit::takeover_guards::apply_lost_create_issuance_rollback(
                    phases, ctx, session, lost,
                ),
            )
        }
    }

    /// Hand this store's decoders to the receiver steps of Core Store.
    impl MongoSandboxStore {
        pub(crate) async fn refresh_incarnation_context(
            &self,
            previous: &OperationContext,
        ) -> Result<Option<OperationContext>, SandboxStoreError> {
            self.core()
                .refresh_incarnation_context(previous, &Self::READBACK)
                .await
        }

        pub(crate) async fn bound_receiver_matches(
            &self,
            ctx: &OperationContext,
            handle: &RuntimeHandle,
            receiver: &RuntimeIdentity,
        ) -> Result<bool, SandboxStoreError> {
            self.core()
                .bound_receiver_matches(ctx, handle, receiver, &Self::READBACK)
                .await
        }

        pub(crate) fn bound_receiver_matches_row(
            row: &Document,
            ctx: &OperationContext,
            handle: &RuntimeHandle,
            receiver: &RuntimeIdentity,
        ) -> Result<bool, SandboxStoreError> {
            CoreStore::bound_receiver_matches_row(row, ctx, handle, receiver, &Self::READBACK)
        }

        pub(crate) async fn reserve_receiver_incarnation(
            &self,
            ctx: &OperationContext,
            target: ReceiverIncarnationTarget<'_>,
        ) -> Result<ReceiverIncarnation, SandboxStoreError> {
            self.core()
                .reserve_receiver_incarnation(self, ctx, target)
                .await
        }

        pub(crate) async fn bind_receiver_incarnation(
            &self,
            ctx: &OperationContext,
            reservation: &ReceiverIncarnation,
            runtime_id: &str,
            receiver: &RuntimeIdentity,
            watermark: Option<&SandboxOwnerWatermark>,
        ) -> Result<SandboxTransportOwner, SandboxStoreError> {
            self.core()
                .bind_receiver_incarnation(self, ctx, reservation, runtime_id, receiver, watermark)
                .await
        }
    }

    /// The phase store with the lifecycle steps that this crate still holds.
    pub(crate) struct MongoSandboxPhases<'a>(SandboxPhases<'a, MongoSandboxStore>);

    impl<'a> std::ops::Deref for MongoSandboxPhases<'a> {
        type Target = SandboxPhases<'a, MongoSandboxStore>;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl MongoSandboxStore {
        pub(crate) fn sandbox_phases(&self, status: &'static str) -> MongoSandboxPhases<'_> {
            MongoSandboxPhases(SandboxPhases {
                store: self,
                status,
            })
        }
    }

    impl MongoSandboxPhases<'_> {
        pub(in crate::store::sandbox_transactions) async fn run_phase_write<T: Send>(
            &self,
            ctx: &OperationContext,
            phase: TransactionPhase,
            write: impl for<'tx> Fn(
                    &'tx Self,
                    &'tx OperationContext,
                    &'tx mut ClientSession,
                ) -> BoxFuture<'tx, Result<Confirmed<T>, ApplyError>>
                + Send,
        ) -> Result<PhaseWrite<T, Transaction>, SandboxStoreError> {
            let measure = || Transaction::begin(ctx.lease.op_kind, phase);
            self.store
                .core()
                .run_phase_write(self, ctx, measure, write)
                .await
        }
    }

    #[async_trait::async_trait]
    impl TimeoutPersistence for MongoSandboxPhases<'_> {
        type Error = SandboxStoreError;

        async fn refresh_incarnation(
            &self,
            ctx: &OperationContext,
        ) -> Result<Option<OperationContext>, SandboxStoreError> {
            self.0.refresh_incarnation(ctx).await
        }

        async fn mark_fencing_rollback(
            &self,
            ctx: &OperationContext,
            cause: Option<RollbackCause>,
        ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
            self.0.mark_fencing_rollback(ctx, cause).await
        }

        async fn schedule_retry(
            &self,
            ctx: &OperationContext,
            ready_at_ms: i64,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            self.0.schedule_retry(ctx, ready_at_ms).await
        }

        fn arm_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64) {
            self.0.arm_retry_wake(wake_at, ready_at_ms);
        }
    }
}

mod operation_renewal {
    use super::atomic_retire::guard_error;
    use super::phase_store::MongoSandboxPhases;
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
    use crate::telemetry::work::lifecycle::TransactionPhase;
    use cma_core_store::guarded::{check_fence, FenceCheck};
    use cma_core_store::sandbox_transactions::phase_write::{finish_readback, PhaseWrite};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};

    impl MongoSandboxPhases<'_> {
        pub(crate) async fn renew_operation_lease(
            &self,
            ctx: &OperationContext,
            now_ms: i64,
        ) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
            match self
                .run_phase_write(ctx, TransactionPhase::Admission, |phases, ctx, session| {
                    Box::pin(phases.renew_in_session(ctx, now_ms, session))
                })
                .await?
            {
                PhaseWrite::Known(result) => Ok(result),
                PhaseWrite::Unknown {
                    session,
                    error,
                    applied: renewed,
                    measurement,
                } => {
                    let result = async {
                        let mut receipt = ctx.clone();
                        receipt.lease = renewed.clone();
                        let mut predicate = self.filters(&receipt, renewed.phase, true)?;
                        predicate.insert("op_lease.lease_until_ms", renewed.lease_until_ms);
                        self.store
                            .read_sandbox_operation_commit(&session, predicate, error)
                            .await?;
                        Ok(Confirmed::Replayed(renewed))
                    }
                    .await;
                    finish_readback(measurement, result)
                }
            }
        }

        async fn renew_in_session(
            &self,
            ctx: &OperationContext,
            now_ms: i64,
            session: &mut mongodb::ClientSession,
        ) -> Result<Confirmed<ActiveOpLease>, ApplyError> {
            let collection = &self.store.sandboxes;
            match check_fence(collection, session, ctx.resource_id(), ctx.lease.op_fence)
                .await
                .map_err(guard_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let Some(mut renewed) = ctx.lease.renew(now_ms) else {
                return Ok(Confirmed::Superseded);
            };
            let mut predicate = self
                .filters(ctx, renewed.phase, true)
                .map_err(ApplyError::Domain)?;
            predicate.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
            let mutation = doc! { "$set": { "op_lease.lease_until_ms": renewed.lease_until_ms } };
            let mut outcome = self
                .write_phase_where_in_session(ctx, session, predicate, mutation.clone())
                .await?;
            if outcome == Confirmed::Superseded && renewed.phase == OpExecPhase::Executing {
                // A concurrent R1 can preserve the lease while advancing its phase.
                let mut rollback = self
                    .filters(ctx, OpExecPhase::FencingRollback, true)
                    .map_err(ApplyError::Domain)?;
                rollback.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
                outcome = self
                    .write_phase_where_in_session(ctx, session, rollback, mutation)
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

enum Receipt {
    Create(SandboxEvent),
    SaveSandbox(
        SandboxEvent,
        Option<command_revival::Receipt>,
        Option<LaunchRepairReceipt>,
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
    store
        .core()
        .check_workspace_ready_parent(session, &current, workspace, read_sandbox)
        .await?;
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

async fn launch_guard_read(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    guard: &crate::store::outbox_debts::GuardRef,
) -> GuardRead {
    match store.outbox_debts().read_guard(session, guard).await {
        Ok(document) => GuardRead::Stored(document),
        Err(crate::store::outbox_debts::WriterError::Mongo(error)) => GuardRead::Driver(error),
        Err(_) => GuardRead::Refused,
    }
}
