use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::receiver_incarnation::ReceiverIncarnation;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{AdapterError, RuntimeHandle, RuntimeStatus, SandboxAdapter};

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
    if current != expected {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(current)
}
