use super::super::permits::ImageUpdateEffect;
use super::super::{conflict, corrupt, ApplyError, ImageUpdateTarget};
use super::{read_batch_dispatch, ImageUpdateBatchDispatch, ANCHOR_DISPATCH, TARGET_DISPATCH};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_operation_runner::fenced_timeout::image_update_rules::{
    dispatch_phase, dispatch_predecessor, dispatch_receiver, DispatchCheck, DispatchIdentity,
    RollbackFields,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::Sandbox;
use mongodb::bson;

// formal: blocked — Qualify the dispatch against the rollback fields on the observed row. | BSON field projection | Pass the phase and presence of all seven stored fields to cma_operation_runner::fenced_timeout::image_update_rules::dispatch_phase. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::executing_image_update_refuses_rollback_evidence_in_both_provider_reads
pub(super) fn dispatch_phase_matches(phase: OpExecPhase, row: &bson::Document) -> bool {
    dispatch_phase(
        phase,
        RollbackFields {
            cause: row.contains_key("op_rollback_cause"),
            reservation: row.contains_key("op_image_update_rollback"),
            dispatch: row.contains_key(ANCHOR_DISPATCH),
            source_stop: row.contains_key(ImageUpdateEffect::SuspendRollbackSource.field()),
            target_stop: row.contains_key(ImageUpdateEffect::SuspendTarget.field()),
            anchor_launch: row.contains_key(ImageUpdateEffect::StartAnchor.field()),
            anchor_stop: row.contains_key(ImageUpdateEffect::SuspendAnchor.field()),
        },
    )
}

pub(super) fn validate_dispatch(
    ctx: &OperationContext,
    row: &bson::Document,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    let current = validate_receiver(ctx, sandbox, target, generation, dispatch)?;
    let boot = &dispatch.receiver.boot_id;
    match dispatch_predecessor(ctx.lease.phase, current, boot, None) {
        DispatchCheck::Accept => return Ok(()),
        DispatchCheck::Refuse => return Err(conflict()),
        DispatchCheck::ReadTarget => (),
    }
    let previous = read_batch_dispatch(row, TARGET_DISPATCH)?;
    let evidence = previous
        .as_ref()
        .map(|prior| {
            validate_receiver(ctx, sandbox, target, target.generation, prior)
                .map(|valid| (valid, prior.receiver.boot_id.as_str()))
        })
        .transpose()?;
    matches!(
        dispatch_predecessor(ctx.lease.phase, current, boot, Some(evidence)),
        DispatchCheck::Accept
    )
    .then_some(())
    .ok_or_else(conflict)
}

// formal: blocked — Match the receiver and payload pinned by this dispatch. | Home identity and cross-crate projections | Core Store lower_hex_64 checks the payload and cma_operation_runner::fenced_timeout::image_update_rules::dispatch_receiver compares the actual Sandbox, Home, boot and generations. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_anchor_dispatch_requires_a_boot_distinct_from_both_predecessors
fn validate_receiver(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<bool, ApplyError> {
    let receiver = &dispatch.receiver;
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?
        .identity()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(dispatch_receiver(
        DispatchIdentity {
            runtime: &target.original.runtime_id,
            sandbox: ctx.resource_id(),
            generation,
            home: &home_identity,
        },
        DispatchIdentity {
            runtime: &dispatch.runtime_id,
            sandbox: &receiver.sandbox_id,
            generation: receiver.generation,
            home: &receiver.home_identity,
        },
        target.original.boot_id.as_deref(),
        &receiver.boot_id,
        cma_core_store::rules::lower_hex_64(dispatch.payload_sha256.as_bytes()),
    ))
}
