//! Drive admitted Sandbox effects with the same application providers.

use std::{
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use cma_sandbox_domain::lease::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};

use crate::scoped_sandbox_dispatch_rules::{
    image_update_sandbox, original_quiescence_required, publication_is_applied,
    publication_signed_millis, scoped_publication_receipt, scoped_rollback_receipt,
    scoped_sandbox_route, ScopedRollbackReceipt, ScopedSandboxReceipt, ScopedSandboxRoute,
};

type ImagePhaseError = PhaseBError<Duration, tokio::time::Instant>;

// formal: blocked — Emit the selected diagnostic with the original opaque digest and tracing subscriber. | SHA-256 and tracing | The subscriber supplies the runtime debug filter. | scoped_sandbox_dispatch::numbered_publication_traces_only_applied
pub fn trace_dispatch(ctx: &OperationContext, event: &'static str) {
    if tracing::enabled!(target: "cma_sandbox_dispatch", tracing::Level::DEBUG) {
        use sha2::{Digest, Sha256};
        tracing::debug!(
            target: "cma_sandbox_dispatch",
            parent: None,
            event,
            kind = ?ctx.lease.op_kind,
            sandbox_sha256 = %format_args!("{:x}", Sha256::digest(ctx.sandbox_id.as_str())),
            operation_sha256 = %format_args!("{:x}", Sha256::digest(&ctx.lease.op_id)),
            op_fence = ctx.lease.op_fence,
            receiver_epoch = ctx.owner_epoch,
            runtime_generation = ctx.runtime_generation,
            "Sandbox operation dispatch"
        );
    }
}

// formal: blocked — Only the selected stopped-source provider is polled. | Runner and provider futures | scoped_sandbox_route | scoped_sandbox_dispatch::numbered_dispatch_polls_only_the_admitted_provider
pub async fn stopped_numbered_source<T, E>(
    kind: MajorOpKind,
    revive: impl Future<Output = Result<Option<T>, E>>,
    update: impl Future<Output = Result<Option<T>, E>>,
) -> Result<Option<T>, E> {
    match scoped_sandbox_route(kind) {
        ScopedSandboxRoute::Revive => revive.await,
        ScopedSandboxRoute::ImageUpdate => update.await,
        ScopedSandboxRoute::ColdCreate
        | ScopedSandboxRoute::PreparedCreate
        | ScopedSandboxRoute::Pause
        | ScopedSandboxRoute::Unsupported => Ok(None),
    }
}

// formal: blocked — Read the original target and invoke quiescence only on the proved recovery route. | Store and provider futures | image_update_sandbox, original_quiescence_required | scoped_sandbox_dispatch::numbered_image_update_quiesces_before_execution
pub async fn execute_numbered_image_update<Target, Receipt, Quiesce>(
    read: impl Future<Output = Result<Option<(Sandbox, Target)>, SandboxStoreError>>,
    quiesce: impl FnOnce(Sandbox) -> Quiesce,
    execute: impl Future<Output = Result<Receipt, ImagePhaseError>>,
) -> Result<Receipt, ImagePhaseError>
where
    Quiesce: Future<Output = Result<(), ImagePhaseError>>,
{
    let sandbox = image_update_sandbox(read.await).ok_or(ImagePhaseError::CustodyLost)?;
    if original_quiescence_required(
        sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|state| state.quiescence.as_ref()),
    ) {
        quiesce(sandbox).await?;
    }
    execute.await
}

// formal: blocked — Poll only the admitted effect. The original retained Store and worker reads also run for an unsupported kind. | provider and Store futures | scoped_sandbox_route | scoped_sandbox_dispatch::numbered_dispatch_polls_only_the_admitted_provider
pub async fn fence_numbered_sandbox<T, E, Retained>(
    kind: MajorOpKind,
    image: impl Future<Output = Result<Option<T>, E>>,
    prepared: impl Future<Output = Result<Option<T>, E>>,
    cold: impl Future<Output = Result<Option<T>, E>>,
    retained: impl FnOnce(ScopedSandboxRoute) -> Retained,
) -> Result<Option<T>, E>
where
    Retained: Future<Output = Result<Option<T>, E>>,
{
    match scoped_sandbox_route(kind) {
        ScopedSandboxRoute::ImageUpdate => image.await,
        ScopedSandboxRoute::PreparedCreate => prepared.await,
        ScopedSandboxRoute::ColdCreate => cold.await,
        other => retained(other).await,
    }
}

// formal: blocked — Sample and render the original clock, then publish only the exact accepted receipt. | SystemTime, Store future and tracing | scoped_publication_receipt, publication_is_applied | scoped_sandbox_dispatch::numbered_publication_traces_only_applied
pub async fn publish_numbered_sandbox<Cold, Prepared, Pause, Revive, Image, Publish>(
    ctx: &OperationContext,
    receipt: ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>,
    publish: impl FnOnce(
        ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>,
        SystemTime,
        String,
    ) -> Publish,
) -> Result<Confirmed<()>, SandboxStoreError>
where
    Publish: Future<Output = Result<Confirmed<()>, SandboxStoreError>>,
{
    let now = SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    let receipt = scoped_publication_receipt(ctx.lease.op_kind, receipt).ok_or(
        SandboxStoreError::InvalidTransaction(
            "receipt does not match the admitted Sandbox operation",
        ),
    )?;
    let publication = publish(receipt, now, at).await;
    if publication_is_applied(publication.as_ref().ok().copied()) {
        trace_dispatch(ctx, "terminal_applied");
    }
    publication
}

// formal: blocked — Read the original wall clock and preserve the existing signed millisecond refusal. | SystemTime and SandboxStoreError | publication_signed_millis | scoped_sandbox_dispatch::numbered_publication_traces_only_applied
pub fn publication_time_ms(time: SystemTime) -> Result<i64, SandboxStoreError> {
    let elapsed = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|value| value.as_millis());
    publication_signed_millis(elapsed).ok_or(SandboxStoreError::InvalidTransaction(
        "invalid publication time",
    ))
}

// formal: blocked — Sample the original rollback clock and forward only the exact admitted receipt. | SystemTime and Store future | scoped_rollback_receipt | scoped_sandbox_dispatch::numbered_publication_traces_only_applied
pub async fn publish_numbered_rollback<Create, Revive, Image, Publish>(
    kind: MajorOpKind,
    receipt: ScopedRollbackReceipt<Create, Revive, Image>,
    publish: impl FnOnce(ScopedRollbackReceipt<Create, Revive, Image>, String) -> Publish,
) -> Result<Confirmed<()>, SandboxStoreError>
where
    Publish: Future<Output = Result<Confirmed<()>, SandboxStoreError>>,
{
    let at = layer2_core::now_rfc3339();
    let receipt =
        scoped_rollback_receipt(kind, receipt).ok_or(SandboxStoreError::InvalidTransaction(
            "rollback receipt does not match the admitted Sandbox operation",
        ))?;
    publish(receipt, at).await
}
