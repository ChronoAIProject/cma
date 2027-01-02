use super::super::permits::ImageUpdateEffect;
use super::super::{conflict, corrupt, ApplyError, ImageUpdateTarget};
use super::{read_batch_dispatch, ImageUpdateBatchDispatch, ANCHOR_DISPATCH, TARGET_DISPATCH};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_operation_runner::fenced_timeout::image_update_rules::{dispatch_phase, RollbackFields};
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
    validate_receiver(ctx, sandbox, target, generation, dispatch)?;
    if ctx.lease.phase != OpExecPhase::FencingRollback {
        return Ok(());
    }
    if let Some(predecessor) = read_batch_dispatch(row, TARGET_DISPATCH)? {
        validate_receiver(ctx, sandbox, target, target.generation, &predecessor)?;
        if predecessor.receiver.boot_id == dispatch.receiver.boot_id {
            return Err(conflict());
        }
    }
    Ok(())
}

fn validate_receiver(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    let receiver = &dispatch.receiver;
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?
        .identity()
        .map_err(|error| corrupt(error.to_string()))?;
    if !cma_core_store::rules::lower_hex_64(dispatch.payload_sha256.as_bytes())
        || dispatch.runtime_id != target.original.runtime_id
        || receiver.sandbox_id != ctx.resource_id()
        || receiver.generation != generation
        || receiver.boot_id.len() != 32
        || !receiver
            .boot_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || target.original.boot_id.as_ref() == Some(&receiver.boot_id)
        || home_identity != receiver.home_identity
    {
        return Err(conflict());
    }
    Ok(())
}
