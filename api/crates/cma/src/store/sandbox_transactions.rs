//! Cross-collection transactions required by the sandbox store contract.
use super::agents::read_agent;
use super::sandbox_events::append_in_transaction;
use super::sandbox_mongo::{signed, wait_for_reconciliation, MongoSandboxStore};
use super::sandboxes::{read_sandbox, sandbox_replacement_fields};
use crate::sandbox::native_retire::{RetirementOutcome, RetirementReceipt};
use cma_core_store::credit_standing::CreditPreflight;
use cma_core_store::notice_publication::NoticePublication;
use cma_core_store::sandbox_transactions::command_revival::RevivalReceipt;
use cma_core_store::sandbox_transactions::sandbox_save::SandboxSaveCalls;
pub(crate) use cma_core_store::sandbox_transactions::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::ClientSession;

mod aggregate_commit_calls;
pub(in crate::store) mod atomic_retire;
pub(in crate::store) mod atomic_update;
mod command_revival_calls;
#[cfg(test)]
mod command_revival_fixtures;
#[cfg(test)]
mod commit {
    use super::*;
    mod terminal_fixtures;
}
#[cfg(test)]
#[path = "sandbox_transactions/launch_repair_receipt_tests.rs"]
mod launch_repair_receipt;
#[cfg(test)]
use cma_core_store::sandbox_transactions::launch_repair_receipt::LaunchRepairReceipt as RepairReceipt;
#[cfg(test)]
type LaunchRepairReceipt = RepairReceipt<crate::store::outbox_debts::GuardRef>;
#[cfg(test)]
#[path = "sandbox_transactions/readback/launch_repair_tests.rs"]
mod launch_repair_tests;
mod repository_failure_calls;
mod takeover_guard_calls;
pub(crate) use cma_core_store::credential_issuance::issued::ReviveIssuanceDisposition;
pub(crate) use cma_core_store::sandbox_transactions::operation_claims::{
    LostIssuance, OwnedLeaseRenewal,
};
pub(in crate::store) use cma_core_store::sandbox_transactions::operation_completion::SandboxTerminalWrite;
pub(in crate::store) use phase_store::MongoSandboxPhases;
use takeover_guard_calls::launch_guard_read;
pub(in crate::store) use takeover_guard_calls::stored_guard;

/// Lend the running transaction to the owner of the notices, when one is installed.
pub(in crate::store) fn stage_notice<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    publication: NoticePublication<'a>,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(async move {
        if let Some(sink) = &store.notice_publication {
            sink.stage(session, publication)
                .await
                .map_err(ApplyError::Driver)?;
        }
        Ok(())
    })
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
        operation_phase::{MeasuredPhase, SandboxPhaseStore, SandboxPhases},
        phase_write::TransactionMeasurement,
        phase_write_rules::MeasuredOutcome,
        receiver_incarnation::{ReceiverIncarnation, ReceiverIncarnationTarget, ReceiverStore},
        takeover_guards::MintRecords,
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
            cma_core_store::sandbox_transactions::image_update_terminal::prepare_rollback_marker(
                &atomic_update::IMAGE_UPDATE_READS,
                row,
                ctx,
                cause,
            )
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

        const MINTS: MintRecords<Self> = takeover_guard_calls::MINTS;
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

/// Judge the payer of this Sandbox in the caller's transaction.
// formal: blocked — Ask the installed standing owner in the same session. | MongoDB driver | No choice here. The standing owner answers, and its refusal is passed on. | launch_grant_repair_checks_fresh_credit_and_replays_without_rechecking
pub(in crate::store) fn check_credit<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut mongodb::ClientSession,
    parent: &'a layer2_core::sandbox::Sandbox,
    credit: Option<&'a CreditPreflight>,
) -> futures_util::future::BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(async move {
        store
            .check_fresh_runtime_credit(session, parent, credit)
            .await
            .map_err(ApplyError::Driver)?
            .map_err(ApplyError::Domain)
    })
}

/// The steps of a Sandbox save that belong to other owners of this store.
fn save_calls(
    store: &MongoSandboxStore,
) -> SandboxSaveCalls<'_, MongoSandboxStore, RevivalReceipt, crate::store::outbox_debts::GuardRef> {
    SandboxSaveCalls {
        store,
        decode: read_sandbox,
        encode: sandbox_replacement_fields,
        preserve_custody: crate::store::native_retirement_action::preserve_custody,
        fence_release: |store, release, lane, session| {
            Box::pin(async move {
                store
                    .fence_released_admission(release, lane, session)
                    .await
                    .map_err(ApplyError::Domain)
            })
        },
        fence_command: |store, session, save| {
            Box::pin(command_revival_calls::fence(store, session, save))
        },
        stage_command_revive: |store, session, current, sandbox, proof| {
            Box::pin(command_revival_calls::stage(
                store, session, current, sandbox, proof,
            ))
        },
        routed_member: aggregate_commit_calls::routed_member,
        read_profile: |store, session, reference| {
            Box::pin(crate::store::sandboxes::read_admitted_workspace_profile(
                store, session, reference,
            ))
        },
        check_credit,
        put_mint_guard: takeover_guard_calls::PLACE_GUARD,
        record_usage: |store, session, event, revision| {
            Box::pin(async move {
                crate::store::sandbox_usage::lifecycle_event(store, session, event, Some(revision))
                    .await?;
                Ok(())
            })
        },
    }
}
