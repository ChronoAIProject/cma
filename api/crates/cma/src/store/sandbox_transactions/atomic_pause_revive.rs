//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::retained_provider_readback::revive_dispatch::revive_dispatch_from_row;
use cma_core_store::retained_provider_readback::revive_readback::{
    RetainedReviveInputs, RetainedReviveRecords,
};
pub(crate) use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::{RuntimeHandle, RuntimeStatus, RuntimeTransitionPermit};
use mongodb::bson::Document;
use mongodb::ClientSession;

#[path = "atomic_pause_revive/admission_calls.rs"]
mod admission_calls;
#[path = "atomic_pause_revive/agent_calls.rs"]
mod agents;
#[path = "atomic_pause_revive/lifecycle_command_calls.rs"]
mod command;
#[path = "atomic_pause_revive/command_calls.rs"]
mod command_calls;
#[path = "atomic_pause_revive/credit.rs"]
mod credit;
#[cfg(test)]
#[path = "atomic_pause_revive/credit_tests.rs"]
mod credit_tests;
use command_calls::{command_apply_error, command_revive};
#[cfg(test)]
#[path = "atomic_pause_revive/dispatch_tests.rs"]
mod dispatch;
#[path = "atomic_pause_revive/pause_calls.rs"]
mod pause_calls;
#[path = "atomic_pause_revive/revive_calls.rs"]
mod revive;
#[path = "atomic_pause_revive/rollback_calls.rs"]
mod rollback_calls;

pub(in crate::store) use command::retained_command_epoch;
pub(in crate::store) use revive::retained_revive_fields;

pub(super) use cma_core_store::sandbox_transactions::retained_admission::numeric_matches;
pub(in crate::store) use cma_core_store::sandbox_transactions::retained_admission::{
    SameImageRevive, RETAINED_OPERATION_RESET_FIELDS,
};

/// A Pause whose credit stop is proved by the evidence of this store.
pub(in crate::store) type RetainedPause<'a> =
    cma_core_store::sandbox_transactions::retained_admission::RetainedPause<
        'a,
        credit::GuardedCreditPause<'a>,
    >;

pub(in crate::store) type RetainedPauseCause<'a> =
    cma_core_store::sandbox_transactions::retained_admission::RetainedPauseCause<
        'a,
        credit::GuardedCreditPause<'a>,
    >;

impl RetainedReviveRecords for MongoSandboxStore {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        crate::store::agents::read_agent(row)
    }

    fn pending_deletions<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        op_fence: u64,
    ) -> BoxFuture<'a, Result<Vec<RetainedDirectoryTombstone>, ApplyError>> {
        Box::pin(self.read_retained_reopen_tombstones(session, sandbox, op_fence))
    }
}

/// Supply this store's decoders to the retained reads in Core Store.
impl MongoSandboxStore {
    pub(crate) async fn read_revive_unlaunched_source(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.core().read_revive_unlaunched_source(self, ctx).await
    }

    pub(crate) async fn read_retained_revive_inputs(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedReviveInputs>, SandboxStoreError> {
        self.core().read_retained_revive_inputs(self, ctx).await
    }

    pub(crate) async fn read_revive_receiver_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        self.core().read_revive_receiver_dispatch(self, ctx).await
    }

    pub(crate) fn revive_dispatch_from_row(
        ctx: &OperationContext,
        row: &Document,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        revive_dispatch_from_row(ctx, row, read_sandbox)
    }

    /// Bind the batch before the worker sends it. A lost response repeats the
    /// same durable dispatch.
    pub(crate) async fn confirm_revive_batch_dispatch(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        payload_sha256: &str,
        tombstones: &[RetainedDirectoryTombstone],
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let dispatch = ReviveBatchDispatch {
            runtime_id: runtime.0.clone(),
            boot_id: observed.boot_id.clone(),
            home_identity: observed.home_identity.clone(),
            payload_sha256: payload_sha256.to_owned(),
            tombstones: tombstones.to_vec(),
        };
        self.core()
            .confirm_revive_batch_dispatch(self, ctx, sandbox, observed, &dispatch)
            .await
    }

    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        self.core().read_revive_resume_replay(self, ctx).await
    }

    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        self.core().read_pause_suspend_replay(self, ctx).await
    }

    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.core()
            .retained_transition_permit(self, ctx, expected, proposed)
            .await
    }

    /// Recheck the retained payer's current standing before sending the saved Resume.
    // formal: blocked — Read the exact retained permit before checking its stored payer. | MongoDB snapshot and cross-crate storage | CoreStore::read_revive_resume_start qualifies the held row, lease and outgoing permit before the credit port reads that decoded owner on the same session. | revive_checks_current_credit_before_resuming_with_the_stored_permit
    pub(crate) async fn check_retained_revive_start(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        outgoing: &RuntimeTransitionPermit,
    ) -> Result<(), SandboxStoreError> {
        use cma_core_store::retained_provider_readback::revive_readback_rules::{
            retained_read_guard, retained_target, RetainedReadGuard, RetainedTarget,
        };
        use cma_core_store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
        use layer2_core::sandbox::lifecycle::MajorOpKind;

        let Some(preflight) = self
            .fresh_runtime_credit(&expected.owner)
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(());
        };
        if !matches!(
            retained_read_guard(
                &ctx.resource,
                ctx.lease.op_kind,
                MajorOpKind::ReviveSandbox,
                ctx.lease.phase,
            ),
            RetainedReadGuard::BeforeDeadline
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        if !matches!(
            retained_target(ctx.lease.op_kind, &ctx.quiescence_target, ctx.runtime_generation),
            Some(RetainedTarget::Revive(_))
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let mut session = GuardedSession::new(
            self.client.start_session().await.map_err(db_unavailable)?,
            true,
        );
        cma_kit_mongo::session::start_snapshot_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let checked = async {
            let parent = self
                .core()
                .read_revive_resume_start(self, ctx, expected, outgoing, &mut session)
                .await?;
            self.check_fresh_runtime_credit(&mut session, &parent, Some(&preflight))
                .await
                .map_err(db_unavailable)?
        }
        .await;
        let mut session = session.disarm();
        let ended = session.abort_guarded().await.map_err(db_unavailable);
        checked.and(ended)
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.core()
            .retained_revive_rollback_permit(self, ctx, expected, proposed)
            .await
    }

    #[cfg(test)]
    async fn read_paused_revive_agents(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, ApplyError> {
        self.core()
            .read_paused_revive_agents(self, sandbox, session)
            .await
    }
}

pub(in crate::store) use cma_core_store::retained_revive_agents::RetainedAgentPublication;
pub(crate) use cma_core_store::sandbox_transactions::revive_publication::CurrentRevivePublication;

fn db_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => db_unavailable(error),
    }
}

pub(super) fn guarded_error(error: GuardedWriteError) -> ApplyError {
    ApplyError::from(error)
}

pub(super) fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

pub(super) fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}
