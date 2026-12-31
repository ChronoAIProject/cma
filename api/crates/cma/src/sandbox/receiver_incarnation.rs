//! Supply the concrete reservation and fenced Store reads to Sandbox Ops.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::receiver_incarnation::ReceiverIncarnation;
use crate::store::MongoSandboxStore;
use cma_sandbox_ops::receiver_incarnation::{self, VerifiedReviveCustody};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};
use layer3_adapter::{RuntimeHandle, RuntimeStatus, SandboxAdapter};

// formal: core — Forward the original authenticated observation and private reservation to the receiver binding driver. | cma_sandbox_ops::receiver_incarnation::bind_verified_receiver
pub(super) async fn bind_verified_receiver(
    store: &MongoSandboxStore,
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    reservation: &ReceiverIncarnation,
    handle: &RuntimeHandle,
    observed: &RuntimeStatus,
) -> Result<OperationContext, SandboxStoreError> {
    receiver_incarnation::bind_verified_receiver(
        adapter,
        ctx,
        reservation.is_bound(),
        handle,
        observed,
        |receiver, watermark| async move {
            let owner = store
                .bind_receiver_incarnation(
                    ctx,
                    reservation,
                    handle.as_str(),
                    &receiver,
                    watermark.as_ref(),
                )
                .await?;
            Ok(owner.epoch)
        },
        async {
            store
                .read_admitted_sandbox_operation(
                    &ctx.sandbox_id,
                    layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()),
                )
                .await
        },
    )
    .await
}

// formal: core — Pass the original clock sample and supply the same lazy server-clock and lease fallback. | cma_sandbox_ops::receiver_incarnation::verify_bound_revive_custody
pub(super) async fn verify_bound_revive_custody(
    store: &MongoSandboxStore,
    bound: &OperationContext,
    initial_lease: &ActiveOpLease,
    clock_sample_ms: i64,
    clock_started: tokio::time::Instant,
) -> Result<Option<VerifiedReviveCustody>, SandboxStoreError> {
    receiver_incarnation::verify_bound_revive_custody(
        bound,
        initial_lease,
        clock_sample_ms,
        clock_started,
        async { store.sandbox_phases("reviving").server_time_ms().await },
        store.read_retained_revive_lease(bound),
    )
    .await
}
