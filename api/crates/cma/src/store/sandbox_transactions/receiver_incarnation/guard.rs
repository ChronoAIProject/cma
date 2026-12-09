use super::*;

pub(super) fn incarnation_guard(
    status: &str,
    ctx: &OperationContext,
    proposed: &ReceiverIncarnation,
) -> Result<Document, SandboxStoreError> {
    let generation = match (ctx.lease.op_kind, ctx.lease.phase) {
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback) => {
            ctx.runtime_generation.checked_add(1)
        }
        (_, OpExecPhase::Executing) => Some(ctx.runtime_generation),
        _ => None,
    };
    if ctx.resource != OperationResource::Sandbox
        || proposed.operation_id != ctx.lease.op_id
        || proposed.member != ctx.lease.owner_member
        || proposed.operation_fence as u64 != ctx.lease.op_fence
        || proposed.phase != ctx.lease.phase
        || generation != Some(proposed.generation as u64)
        || proposed.runtime_id.is_empty()
        || !layer3_adapter::valid_home_identity(&proposed.home_identity)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut filter = sandbox_phase_filter(status, ctx, ctx.lease.phase, true)?;
    filter.remove("owner_epoch");
    let guards = filter
        .get_document_mut("$expr")
        .map_err(corrupt)?
        .get_array_mut("$and")
        .map_err(corrupt)?;
    let epoch_guard = guards
        .iter()
        .position(|guard| {
            guard
                .as_document()
                .and_then(|condition| condition.get_array("$in").ok())
                .and_then(|args| args.first())
                == Some(&Bson::Document(doc! {"$type": "$owner_epoch"}))
        })
        .ok_or_else(|| corrupt("phase predicate lost its owner epoch guard"))?;
    guards.remove(epoch_guard);
    filter.insert("revision", proposed.revision);
    Ok(filter)
}
