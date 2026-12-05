use super::*;
use layer3_adapter::RuntimeHandle;

impl MongoSandboxStore {
    pub(crate) async fn refresh_incarnation_context(
        &self,
        previous: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !matches!(
            previous.lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
            return Ok(Some(previous.clone()));
        }
        let shard = layer2_core::sandbox_shard_id(previous.sandbox_id.as_str());
        let Some(current) = self
            .read_admitted_sandbox_operation(&previous.sandbox_id, shard)
            .await?
        else {
            return Ok(None);
        };
        let mut expected = previous.clone();
        expected.lease.lease_until_ms = current.lease.lease_until_ms;
        expected.owner_epoch = current.owner_epoch;
        if current != expected || current.owner_epoch < previous.owner_epoch {
            return Ok(None);
        }
        if current.owner_epoch == previous.owner_epoch {
            return Ok(Some(current));
        }
        let status = persisted_sandbox_status(current.lease.op_kind)?.as_str();
        let filter = sandbox_phase_filter(status, &current, current.lease.phase, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let Some(incarnation) = read_incarnation(&row, incarnation_field(current.lease.phase))?
        else {
            return Ok(None);
        };
        let Some(binding) = &incarnation.binding else {
            return Ok(None);
        };
        let owner = &binding.owner;
        let handle = RuntimeHandle::new(&incarnation.runtime_id);
        Ok(
            matches_bound_row(&row, &incarnation, &current, &handle, &owner.runtime)?
                .then_some(current),
        )
    }

    /// A dispatch or existing provider boot alone cannot authorize the
    /// receiver. Reload the exact bound owner under the live operation fence.
    pub(crate) async fn bound_receiver_matches(
        &self,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
    ) -> Result<bool, SandboxStoreError> {
        let status = persisted_sandbox_status(ctx.lease.op_kind)?.as_str();
        let filter = sandbox_phase_filter(status, ctx, ctx.lease.phase, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(false);
        };
        let field = incarnation_field(ctx.lease.phase);
        let Some(incarnation) = read_incarnation(&row, field)? else {
            return Ok(false);
        };
        matches_bound_row(&row, &incarnation, ctx, handle, receiver)
    }
}

fn matches_bound_row(
    row: &Document,
    incarnation: &ReceiverIncarnation,
    ctx: &OperationContext,
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
) -> Result<bool, SandboxStoreError> {
    validate_incarnation_row(row, incarnation)?;
    let Some(binding) = &incarnation.binding else {
        return Ok(false);
    };
    Ok(incarnation.operation_id == ctx.lease.op_id
        && incarnation.operation_fence as u64 == ctx.lease.op_fence
        && incarnation.phase == ctx.lease.phase
        && incarnation.member == ctx.lease.owner_member
        && incarnation.runtime_id == handle.as_str()
        && &binding.owner.runtime == receiver
        && binding.owner.epoch == ctx.owner_epoch
        && row.get(CURRENT_OWNER) == Some(&value(&binding.owner)?))
}

/// The claim transaction must fence unbound reservations as well as the
/// installed owner. Both image update legs remain visible during takeover.
pub(in crate::store) fn epoch_after_reservations(
    row: &Document,
    proposed: u64,
) -> Result<u64, SandboxStoreError> {
    let highest = [
        read_incarnation(row, EXECUTING)?,
        read_incarnation(row, ROLLBACK)?,
    ]
    .iter()
    .flatten()
    .filter_map(ReceiverIncarnation::highest_epoch)
    .max();
    match highest {
        Some(epoch) => epoch
            .checked_add(1)
            .map(|next| proposed.max(next as u64))
            .ok_or_else(|| corrupt("Sandbox receiver epoch is exhausted")),
        None => Ok(proposed),
    }
}
