//! Bind numbered recovery quiescence to the CMA worker and Store.

use std::time::SystemTime;

use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered as quiescence;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};

use super::SandboxWorker;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::MongoSandboxStore;

// formal: blocked — Bind the existing Rotating claim read to the shared confirmation. | MongoSandboxStore claim read | quiescence::confirm_quiescence_claim | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::quiescence_recovery_tests::quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt
pub(super) async fn confirm_quiescence_claim(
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
}
