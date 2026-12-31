//! Bind verified receiver custody and recheck the retained Revive lease.

use std::future::Future;

use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};
use layer3_adapter::{
    owner_protocol::SandboxOwnerWatermark, wire::v4::RuntimeIdentity, AdapterError, RuntimeHandle,
    RuntimeStatus, SandboxAdapter,
};
use tokio::time::Instant;

use crate::{
    receiver_incarnation_rules::{
        bound_receiver_current, receiver_clock_source, receiver_watermark_failure,
        receiver_watermark_plan, renewed_revive_lease, ReceiverClockSource, WatermarkDisposition,
        WatermarkFailure, WatermarkPlan,
    },
    unpublished_recovery_rules::revive_custody_estimate,
};

pub struct VerifiedReviveCustody {
    pub now_ms: i64,
    pub lease: ActiveOpLease,
}

// formal: blocked — Reuse the exact attempt clock sample or take a local timestamp before one Store read and cache only its success. | Tokio Instant and Store clock future | receiver_clock_source | receiver_incarnation::receiver_clock_caches_only_a_successful_server_observation
pub async fn resolve_receiver_server_clock<E>(
    cache: &mut Option<(i64, Instant)>,
    server_time: impl Future<Output = Result<i64, E>>,
) -> Result<(i64, Instant), E> {
    if let ReceiverClockSource::Reuse(sampled) = receiver_clock_source(*cache) {
        return Ok(sampled);
    }
    let sampled_at = Instant::now();
    let sampled = (server_time.await?, sampled_at);
    *cache = Some(sampled);
    Ok(sampled)
}

/// Take the ownership watermark from the authenticated, verified replacement.
// formal: blocked — Read the provider watermark only when needed, perform the original fenced bind and read back its new owner. | SandboxAdapter and durable receiver binding | receiver_watermark_plan, receiver_watermark_failure, bound_receiver_current | receiver_incarnation::receiver_bind_keeps_the_watermark_and_readback_order
pub async fn bind_verified_receiver<Bind, Bound>(
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    bound_before: bool,
    handle: &RuntimeHandle,
    observed: &RuntimeStatus,
    bind: Bind,
    readback: impl Future<Output = Result<Option<OperationContext>, SandboxStoreError>>,
) -> Result<OperationContext, SandboxStoreError>
where
    Bind: FnOnce(RuntimeIdentity, Option<SandboxOwnerWatermark>) -> Bound,
    Bound: Future<Output = Result<u64, SandboxStoreError>>,
{
    let receiver = RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        boot_id: observed.boot_id.clone(),
        home_identity: observed.home_identity.clone(),
    };
    let watermark = match receiver_watermark_plan(bound_before, observed.owner_watermark.as_ref()) {
        WatermarkPlan::Skip => None,
        WatermarkPlan::Observed(watermark) => Some(watermark.clone()),
        WatermarkPlan::Read => match adapter
            .read_sandbox_owner_watermark(handle, &receiver)
            .await
        {
            Ok(watermark) => Some(watermark),
            Err(error) => match receiver_watermark_failure(watermark_failure(&error)) {
                WatermarkDisposition::Continue => None,
                WatermarkDisposition::Conflict => return Err(SandboxStoreError::Conflict),
                WatermarkDisposition::Corrupt => {
                    return Err(SandboxStoreError::Corrupt(error.to_string()))
                }
            },
        },
    };
    let epoch = bind(receiver, watermark).await?;
    let current = readback.await?.ok_or(SandboxStoreError::Conflict)?;
    if !bound_receiver_current(current.receiver_claim(), ctx.receiver_claim(), epoch) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(current)
}

/// Use the original monotonic estimate before asking the Store for live custody.
// formal: blocked — Observe the clock only for the original lease, then read the live clock and lease only when the estimate cannot prove custody. | Tokio Instant and durable clock/lease reads | revive_custody_estimate, renewed_revive_lease | receiver_incarnation::retained_revive_reads_clock_then_lease_only_when_needed
pub async fn verify_bound_revive_custody(
    bound: &OperationContext,
    initial_lease: &ActiveOpLease,
    clock_sample_ms: i64,
    clock_started: tokio::time::Instant,
    read_clock: impl Future<Output = Result<i64, SandboxStoreError>>,
    read_lease: impl Future<Output = Result<Option<ActiveOpLease>, SandboxStoreError>>,
) -> Result<Option<VerifiedReviveCustody>, SandboxStoreError> {
    if !bound.lease.renews(initial_lease) {
        return Ok(None);
    }
    let elapsed_ms = i64::try_from(clock_started.elapsed().as_millis()).unwrap_or(i64::MAX);
    if let Some(estimated_now_ms) = revive_custody_estimate(
        clock_sample_ms,
        elapsed_ms,
        bound.lease.lease_until_ms,
        bound.lease.deadline_at_ms,
    ) {
        return Ok(Some(VerifiedReviveCustody {
            now_ms: estimated_now_ms,
            lease: bound.lease.clone(),
        }));
    }
    let now_ms = read_clock.await?;
    let lease = read_lease.await?;
    Ok(renewed_revive_lease(initial_lease, lease, now_ms)
        .map(|lease| VerifiedReviveCustody { now_ms, lease }))
}

// formal: blocked — Project each original foreign error variant into the exact receiver failure class. | AdapterError | receiver_watermark_failure | receiver_incarnation::receiver_bind_keeps_the_watermark_and_readback_order
fn watermark_failure(error: &AdapterError) -> WatermarkFailure {
    match error {
        AdapterError::Unavailable(_) => WatermarkFailure::Unavailable,
        AdapterError::Unsupported(_) => WatermarkFailure::Unsupported,
        AdapterError::AccessRevoked => WatermarkFailure::Revoked,
        AdapterError::PromptNotWritten(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::Rejected(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::StaleFence { .. }
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeLedgerHold(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_) => WatermarkFailure::Other,
    }
}
