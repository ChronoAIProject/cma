use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::receiver_incarnation::ReceiverIncarnation;
use crate::store::MongoSandboxStore;
use cma_sandbox_ops::unpublished_recovery_rules::{
    receiver_context_current, receiver_lease_live, revive_custody_estimate,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{AdapterError, RuntimeHandle, RuntimeStatus, SandboxAdapter};

pub(super) struct VerifiedReviveCustody {
    pub(super) now_ms: i64,
    pub(super) lease: ActiveOpLease,
}

/// Take the ownership watermark from the authenticated, verified replacement.
/// Placement and Mongo custody still have to match at the bind and challenge.
pub(super) async fn bind_verified_receiver(
    store: &MongoSandboxStore,
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    reservation: &ReceiverIncarnation,
    handle: &RuntimeHandle,
    observed: &RuntimeStatus,
) -> Result<OperationContext, SandboxStoreError> {
    let receiver = RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        boot_id: observed.boot_id.clone(),
        home_identity: observed.home_identity.clone(),
    };
    let watermark = if reservation.is_bound() {
        None
    } else if let Some(watermark) = &observed.owner_watermark {
        Some(watermark.clone())
    } else {
        match adapter
            .read_sandbox_owner_watermark(handle, &receiver)
            .await
        {
            Ok(watermark) => Some(watermark),
            Err(AdapterError::Unavailable(_) | AdapterError::Unsupported(_)) => None,
            Err(AdapterError::AccessRevoked) => return Err(SandboxStoreError::Conflict),
            Err(error) => return Err(SandboxStoreError::Corrupt(error.to_string())),
        }
    };
    let owner = store
        .bind_receiver_incarnation(
            ctx,
            reservation,
            handle.as_str(),
            &receiver,
            watermark.as_ref(),
        )
        .await?;
    let current = store
        .read_admitted_sandbox_operation(
            &ctx.sandbox_id,
            layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()),
        )
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    let mut expected = ctx.clone();
    expected.owner_epoch = owner.epoch;
    expected.lease.lease_until_ms = current.lease.lease_until_ms;
    if !receiver_context_current(
        current == expected,
        ctx.lease.lease_until_ms,
        current.lease.lease_until_ms,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(current)
}

/// Confirm retained Revive custody from the already-bound `OperationContext`
/// using a monotonic upper bound on the Mongo server clock. Falls back to a
/// live server-clock and lease read only if that conservative bound reaches
/// lease expiry or the hard deadline.
pub(super) async fn verify_bound_revive_custody(
    store: &MongoSandboxStore,
    bound: &OperationContext,
    initial_lease: &ActiveOpLease,
    clock_sample_ms: i64,
    clock_started: tokio::time::Instant,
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
    let now_ms = store.sandbox_phases("reviving").server_time_ms().await?;
    let Some(lease) = store
        .read_retained_revive_lease(bound)
        .await?
        .filter(|lease| lease.renews(initial_lease))
    else {
        return Ok(None);
    };
    if !receiver_lease_live(now_ms, lease.lease_until_ms) {
        return Ok(None);
    }
    Ok(Some(VerifiedReviveCustody { now_ms, lease }))
}
