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
        let advanced_fence = current.lease.op_fence != previous.lease.op_fence;
        if advanced_fence
            && (!reuses_revive_receiver(&current)
                || current.lease.op_fence < previous.lease.op_fence
                || current.lease.originating_fence() != previous.lease.originating_fence())
        {
            return Ok(None);
        }
        let mut expected = previous.clone();
        if advanced_fence {
            // The first reacquisition makes the original fence explicit.
            // Compare its value above and the rest of the lineage here.
            if current.lease.op_id != previous.lease.op_id
                || current.lease.op_kind != previous.lease.op_kind
                || current.lease.phase != previous.lease.phase
                || current.lease.owner_member != previous.lease.owner_member
                || current.lease.deadline_at_ms != previous.lease.deadline_at_ms
            {
                return Ok(None);
            }
            expected.lease = current.lease.clone();
        } else {
            expected.lease.lease_until_ms = current.lease.lease_until_ms;
        }
        expected.owner_epoch = current.owner_epoch;
        if current != expected || current.owner_epoch < previous.owner_epoch {
            return Ok(None);
        }
        if !advanced_fence && current.owner_epoch == previous.owner_epoch {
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
        Self::bound_receiver_matches_row(&row, ctx, handle, receiver)
    }

    pub(crate) fn bound_receiver_matches_row(
        row: &Document,
        ctx: &OperationContext,
        handle: &RuntimeHandle,
        receiver: &RuntimeIdentity,
    ) -> Result<bool, SandboxStoreError> {
        let field = incarnation_field(ctx.lease.phase);
        let Some(incarnation) = read_incarnation(row, field)? else {
            return Ok(false);
        };
        matches_bound_row(row, &incarnation, ctx, handle, receiver)
    }
}

fn reuses_revive_receiver(ctx: &OperationContext) -> bool {
    ctx.lease.op_kind == MajorOpKind::ReviveSandbox && ctx.lease.phase == OpExecPhase::Executing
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
    let bound_fence = u64::try_from(incarnation.operation_fence).map_err(corrupt)?;
    let current_fence = ctx.lease.op_fence;
    let fence_matches = bound_fence == current_fence
        || (reuses_revive_receiver(ctx)
            && ctx.lease.originating_fence() <= bound_fence
            && bound_fence < current_fence
            && receiver.generation == ctx.runtime_generation);
    Ok(incarnation.operation_id == ctx.lease.op_id
        && bound_fence > 0
        && fence_matches
        && incarnation.phase == ctx.lease.phase
        && incarnation.member == ctx.lease.owner_member
        && binding.owner.instance_id == ctx.lease.owner_member
        && incarnation.runtime_id == handle.as_str()
        && &binding.owner.runtime == receiver
        && read_epoch(row)?
            == Some(signed(ctx.owner_epoch, "Sandbox owner epoch").map_err(corrupt)?)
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
