//! Bind numbered recovery quiescence to the CMA worker and Store.

use std::time::SystemTime;

use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered as quiescence;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};

use super::SandboxWorker;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::MongoSandboxStore;

// formal: core — Bind the existing Rotating claim read to the shared confirmation. | cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered::confirm_quiescence_claim
pub(super) async fn confirm_quiescence_claim(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), SandboxStoreError> {
    quiescence::confirm_quiescence_claim(read_quiescence_claim(store, ctx)).await
}

// formal: core — Read the original numbered claim in the Rotating phase. | crate::store::MongoSandboxStore::sandbox_phases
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
    // formal: core — Supply the current Store and provider interfaces to the numbered recovery driver. | cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered::quiesce_unpublished_runtime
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
            self.quiescence_receipt(&sandbox, now, Some((store, ctx))),
            |mutation| store.commit_runtime_recovery_quiescence(ctx, mutation),
        )
        .await
    }
}

#[cfg(test)]
pub(super) use quiescence::{quiescence_failure, quiescence_failure_kind};
