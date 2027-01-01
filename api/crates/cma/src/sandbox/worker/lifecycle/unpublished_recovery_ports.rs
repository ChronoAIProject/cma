use cma_operation_runner::fenced_timeout::revive::{ReviveRollbackPort, ReviveStopAuthority};
use cma_sandbox_ops::worker::lifecycle::{
    unpublished_recovery as recovery, unpublished_recovery_numbered as quiescence,
};
use layer2_core::sandbox::{
    Sandbox, SandboxStatus, SandboxStoreError, SandboxUnpublishedRecoveryQuiescence,
};
use layer3_adapter::{AdapterError, RuntimeAdoptionRequest, RuntimeTransitionPermit};
use std::time::SystemTime;

use super::super::SandboxWorker;
use super::home_recovery::retained_revive_successor;
use super::native_pause_revive::RetainedReviveRollback;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::MongoSandboxStore;

// formal: blocked — Bind the existing Rotating claim read to the shared confirmation. | MongoSandboxStore claim read | quiescence::confirm_quiescence_claim | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::quiescence_recovery_tests::quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt
async fn confirm_quiescence_claim(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), SandboxStoreError> {
    quiescence::confirm_quiescence_claim(read_quiescence_claim(store, ctx)).await
}

// formal: blocked — Read the original numbered claim in the Rotating phase. | MongoSandboxStore | TimeoutPersistence::confirm_claim | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::quiescence_recovery_tests::quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt
async fn read_quiescence_claim(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<Confirmed<()>, SandboxStoreError> {
    store
        .sandbox_phases(SandboxStatus::Rotating.as_str())
        .confirm_claim(ctx)
        .await
}

impl SandboxWorker {
    // formal: blocked — Supply the current Store and provider interfaces to the numbered recovery driver. | MongoSandboxStore and SandboxAdapter | quiescence::quiesce_unpublished_runtime | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::quiescence_recovery_tests::quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt
    pub(crate) async fn quiesce_unpublished_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), PhaseBError> {
        quiescence::quiesce_unpublished_runtime(
            ctx,
            &sandbox,
            now,
            self.config.retry_delay,
            || read_quiescence_claim(store, ctx),
            self.quiescence_receipt(&sandbox, now, store, ctx),
            |mutation| store.commit_runtime_recovery_quiescence(ctx, mutation),
        )
        .await
    }

    // formal: blocked — Bind the original Store reads and provider to the quiescence receipt driver. | MongoSandboxStore and SandboxAdapter | recovery::quiescence_receipt | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::no_agent_crashloop_recovery_keeps_original_home_pending_workspace_and_reserved_floor
    async fn quiescence_receipt(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<SandboxUnpublishedRecoveryQuiescence, SandboxStoreError> {
        recovery::quiescence_receipt(
            self.dependencies.adapter.as_ref(),
            &self.config.deployment_id,
            sandbox,
            now,
            || self.lifecycle_state_matches(sandbox),
            self.lifecycle_agents(sandbox),
            confirm_quiescence_claim(store, ctx),
        )
        .await
    }

    // formal: blocked — Bind the original Store and scoped provider to the private rollback receipt. | MongoSandboxStore and SandboxAdapter | recovery::fence_retained_revive_for_rollback | sandbox::worker_tests::home_restore_reader_tests::restore_pin_after_confirmed_absence_fences_revive_rollback_publication
    pub(in crate::sandbox) async fn fence_retained_revive_for_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> layer3_adapter::Result<Option<RetainedReviveRollback>> {
        recovery::fence_retained_revive_for_rollback(
            &ReviveRollbackEffects {
                worker: self,
                store,
                ctx,
                sandbox,
            },
            &self.config.deployment_id,
            sandbox,
        )
        .await
        .map(|receipt| receipt.map(RetainedReviveRollback::from))
    }
}

struct ReviveRollbackEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
}

impl ReviveStopAuthority for ReviveRollbackEffects<'_> {
    // formal: no decision — Borrow the same current operation used for all retained permits and provider calls.
    fn rollback_context(&self) -> &OperationContext {
        self.ctx
    }
}

impl ReviveRollbackPort for ReviveRollbackEffects<'_> {
    type Target = RuntimeAdoptionRequest;
    type Permit = RuntimeTransitionPermit;
    type Error = AdapterError;

    // formal: blocked — Read the original Store Resume permit. | MongoSandboxStore | Runner confirm_revive_stop | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::revive_timeout_fences_before_failing_wake_command
    async fn read_resume_permit(&self) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.store
            .retained_transition_permit(self.ctx, self.sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }

    // formal: blocked — Recheck scoped replay authority before the provider fence. | scoped provider placement and SandboxAdapter | provider_replay_authorized | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::revive_timeout_fences_before_failing_wake_command
    async fn fence_resume(
        &self,
        original: &Self::Target,
        permit: Self::Permit,
    ) -> Result<bool, Self::Error> {
        if !super::home_recovery::provider_replay_authorized(self.ctx, &permit)? {
            return Ok(false);
        }
        self.worker
            .dependencies
            .adapter
            .fence_runtime_transition(original, &permit)
            .await?;
        Ok(true)
    }

    // formal: blocked — Ask the original provider to verify the exact target. | SandboxAdapter | Runner confirm_revive_stop | sandbox::worker_tests::home_restore_reader_tests::restore_pin_after_confirmed_absence_fences_revive_rollback_publication
    async fn verify_suspended(&self, target: &Self::Target) -> Result<(), Self::Error> {
        self.worker
            .dependencies
            .adapter
            .verify_suspended_runtime(target)
            .await
    }

    // formal: blocked — Project the admitted successor request at this generation. | Sandbox aggregate and Sandbox Ops provider request constructor | retained_revive_successor | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
    fn replacement(&self, original: &Self::Target) -> Self::Target {
        retained_revive_successor(self.sandbox, original, self.ctx.runtime_generation)
    }

    // formal: blocked — Supply the original placement and Store permit adapters. | scoped provider placement and MongoSandboxStore | recovery::retained_revive_rollback_permit | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
    async fn reserve_suspend(
        &self,
        replacement: &Self::Target,
    ) -> Result<Option<Self::Permit>, Self::Error> {
        recovery::retained_revive_rollback_permit(
            self.worker.dependencies.adapter.as_ref(),
            self.ctx,
            replacement,
            || super::home_recovery::rollback_provider_placement(self.ctx),
            |proposed| async move {
                self.store
                    .retained_revive_rollback_permit(self.ctx, self.sandbox, Some(&proposed))
                    .await
            },
        )
        .await
    }

    // formal: blocked — Check original scoped provider placement. | scoped provider placement | rollback_scope_result | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
    fn check_rollback_placement(&self) -> Result<bool, Self::Error> {
        super::home_recovery::rollback_provider_placement(self.ctx)
    }

    // formal: blocked — Submit the exact accepted permit to the original provider. | SandboxAdapter | Runner confirm_revive_stop | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::b3_late_batch_c_loses_to_same_fence_rollback
    async fn stop_replacement(
        &self,
        replacement: &Self::Target,
        permit: Self::Permit,
    ) -> Result<(), Self::Error> {
        self.worker
            .dependencies
            .adapter
            .suspend_runtime_with_permit(replacement, &permit)
            .await
    }
}
