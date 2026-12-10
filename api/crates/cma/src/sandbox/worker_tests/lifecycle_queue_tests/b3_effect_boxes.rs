//! Synchronous constructors for the MongoDB lifecycle queue tests.
//!
//! Each constructor builds its child future in its own short-lived frame and
//! pins it on the heap, so the awaiting scenario's poll frame keeps only the
//! pointer. Boxing inside an async caller still reserves the construction
//! temporary on that caller's stack.

use std::future::Future;

use futures_util::future::LocalBoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeHandle, RuntimeStatus};

use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::lifecycle::native_pause_revive::{
    RetainedPauseReceipt, RetainedReviveBatch, RetainedReviveRollback,
};
use crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch;
use crate::sandbox::worker::lifecycle::support::RetainedEffectError;
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

/// Build a race operand whose type the scenario cannot name.
pub(super) fn boxed<'a, F>(construct: impl FnOnce() -> F) -> LocalBoxFuture<'a, F::Output>
where
    F: Future + 'a,
{
    Box::pin(construct())
}

/// Place an already boxed effect in the fixture receiver scope.
pub(super) fn placed<'a, T: 'a>(
    store: &'a MongoSandboxStore,
    claim: &'a OperationContext,
    effect: LocalBoxFuture<'a, T>,
) -> LocalBoxFuture<'a, T> {
    Box::pin(retained_fixture_scope(
        store,
        claim,
        "fixture-version",
        effect,
    ))
}

/// Place an already boxed batch dispatch after its synthetic provider Resume.
pub(super) fn dispatch_placed<'a, T: 'a>(
    store: &'a MongoSandboxStore,
    claim: &'a OperationContext,
    effect: LocalBoxFuture<'a, T>,
) -> LocalBoxFuture<'a, T> {
    Box::pin(retained_dispatch_fixture_scope(store, claim, effect))
}

pub(super) fn admitted_effect<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    effects: &'a RetainedSandboxEffects,
) -> LocalBoxFuture<'a, Result<Outcome, ExecError>> {
    Box::pin(worker.execute_admitted(store, ctx, effects))
}

pub(super) fn pause_effect<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
) -> LocalBoxFuture<'a, Result<RetainedPauseReceipt, PhaseBError>> {
    Box::pin(worker.execute_retained_pause(store, ctx))
}

pub(super) fn pause_cancellation_proof<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    current: &'a Sandbox,
) -> LocalBoxFuture<'a, layer3_adapter::Result<Option<QuiescenceProof>>> {
    Box::pin(worker.fence_retained_pause_for_cancellation(store, ctx, current))
}

pub(super) fn cancelled_pause_publication<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    proof: QuiescenceProof,
    cause: RollbackCause,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(worker.publish_cancelled_retained_pause(store, ctx, proof, cause, at))
}

pub(super) fn retained_resume<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    admitted_image: &'a str,
    generation: u64,
    funded_until: Option<u64>,
) -> LocalBoxFuture<'a, Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError>> {
    Box::pin(worker.resume_retained_sandbox(
        store,
        ctx,
        sandbox,
        admitted_image,
        generation,
        funded_until,
    ))
}

pub(super) fn reopen_dispatch<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    runtime: &'a RuntimeHandle,
    observed: &'a RuntimeStatus,
    batch: RetainedReopenBatch,
) -> LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>> {
    Box::pin(worker.dispatch_retained_reopen(store, ctx, sandbox, runtime, observed, batch))
}

pub(super) fn revive_publication<'a>(
    receipt: RetainedReviveBatch,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    now_ms: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(store, ctx, now_ms, at))
}

pub(super) fn revive_rollback_proof<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    current: &'a Sandbox,
) -> LocalBoxFuture<'a, layer3_adapter::Result<Option<RetainedReviveRollback>>> {
    Box::pin(worker.fence_retained_revive_for_rollback(store, ctx, current))
}

pub(super) fn revive_rollback_publication<'a>(
    receipt: RetainedReviveRollback,
    store: &'a MongoSandboxStore,
    custody: &'a MongoSandboxCredentialStore,
    ctx: &'a OperationContext,
    cause: RollbackCause,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(store, custody, ctx, cause, at))
}

/// Prove the exact retained runtime absent and publish the Revive rollback.
/// Both children are boxed before this frame awaits them.
pub(super) fn rollback_publication<'a>(
    store: &'a MongoSandboxStore,
    custody: &'a MongoSandboxCredentialStore,
    worker: &'a SandboxWorker,
    ctx: &'a OperationContext,
    current: &'a Sandbox,
    cause: RollbackCause,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(publish_revive_rollback(
        store, custody, worker, ctx, current, cause, at,
    ))
}

async fn publish_revive_rollback(
    store: &MongoSandboxStore,
    custody: &MongoSandboxCredentialStore,
    worker: &SandboxWorker,
    ctx: &OperationContext,
    current: &Sandbox,
    cause: RollbackCause,
    at: &str,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let receipt = placed(
        store,
        ctx,
        revive_rollback_proof(worker, store, ctx, current),
    )
    .await
    .unwrap()
    .expect("exact retained runtime has no compute");
    revive_rollback_publication(receipt, store, custody, ctx, cause, at).await
}
