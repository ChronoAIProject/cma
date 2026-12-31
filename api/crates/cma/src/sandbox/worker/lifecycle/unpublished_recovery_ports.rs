use cma_operation_runner::fenced_timeout::revive::{ReviveRollbackPort, ReviveStopAuthority};
use cma_sandbox_ops::worker::lifecycle::unpublished_recovery as recovery;
use layer2_core::sandbox::{Sandbox, SandboxStoreError, SandboxUnpublishedRecoveryQuiescence};
use layer3_adapter::{AdapterError, RuntimeAdoptionRequest, RuntimeTransitionPermit};
use std::time::SystemTime;

use super::super::SandboxWorker;
use super::home_recovery::retained_revive_successor;
use super::native_pause_revive::RetainedReviveRollback;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

#[path = "unpublished_recovery_numbered.rs"]
mod numbered;

pub(super) use recovery::retained_revive_has_restore_pin;

impl SandboxWorker {
    // formal: core — Bind the original Store reads and provider to the complete quiescence receipt driver. | recovery::quiescence_receipt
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
            numbered::confirm_quiescence_claim(store, ctx),
        )
        .await
    }

    // formal: core — Bind the original Store and scoped provider port to the private rollback receipt. | recovery::fence_retained_revive_for_rollback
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
    // formal: data — Borrow the same current operation used for all retained permits and provider calls.
    fn rollback_context(&self) -> &OperationContext {
        self.ctx
    }
}

impl ReviveRollbackPort for ReviveRollbackEffects<'_> {
    type Target = RuntimeAdoptionRequest;
    type Permit = RuntimeTransitionPermit;
    type Error = AdapterError;

    // formal: core — Read the original Store Resume permit. | MongoSandboxStore::retained_transition_permit
    async fn read_resume_permit(&self) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.store
            .retained_transition_permit(self.ctx, self.sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }

    // formal: core — Recheck scoped replay authority before the provider fence. | super::home_recovery::provider_replay_authorized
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

    // formal: core — Ask the original provider to verify the exact target. | SandboxAdapter::verify_suspended_runtime
    async fn verify_suspended(&self, target: &Self::Target) -> Result<(), Self::Error> {
        self.worker
            .dependencies
            .adapter
            .verify_suspended_runtime(target)
            .await
    }

    // formal: core — Project the admitted successor request at this generation. | retained_revive_successor
    fn replacement(&self, original: &Self::Target) -> Self::Target {
        retained_revive_successor(self.sandbox, original, self.ctx.runtime_generation)
    }

    // formal: core — Supply the original placement and Store permit adapters. | recovery::retained_revive_rollback_permit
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

    // formal: core — Check original scoped provider placement. | super::home_recovery::rollback_provider_placement
    fn check_rollback_placement(&self) -> Result<bool, Self::Error> {
        super::home_recovery::rollback_provider_placement(self.ctx)
    }

    // formal: core — Submit the exact accepted permit to the original provider. | SandboxAdapter::suspend_runtime_with_permit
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
