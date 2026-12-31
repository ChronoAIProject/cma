//! Bind one batch to the receiver of its leg.

use super::super::image_update_batch_rules::{
    anchor_follows_target, batch_receiver_admitted, AllowedReceiver, BatchReceiver,
};
use super::super::image_update_permits::ImageUpdateTarget;
use super::super::recovery_pause::TARGET_DISPATCH;
use super::super::{conflict, corrupt, ApplyError};
use super::{read_batch_dispatch, ImageUpdateBatchDispatch};
use crate::retained_provider_readback::revive_dispatch_rules::lower_hex_32;
use crate::rules::lower_hex_64;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::Document;

// formal: core — Judge the receiver of the batch, then the batch of the target that a rollback follows. | BSON decoder | validate_receiver judges both receivers by batch_receiver_admitted. | sandbox_transactions::image_update_batch_rules::anchor_follows_target
pub fn validate_dispatch(
    ctx: &OperationContext,
    row: &Document,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    validate_receiver(ctx, sandbox, target, generation, dispatch)?;
    let follows = anchor_follows_target(
        ctx.lease.phase,
        || read_batch_dispatch(row, TARGET_DISPATCH),
        |earlier| validate_receiver(ctx, sandbox, target, target.generation, earlier),
        |earlier| earlier.receiver.boot_id == dispatch.receiver.boot_id,
    )?;
    if follows {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: core — Compare the named receiver with the row, the operation and the Home. | Sandbox aggregate | lower_hex_32 and lower_hex_64 judge the form of the boot and of the payload. | sandbox_transactions::image_update_batch_rules::batch_receiver_admitted
fn validate_receiver(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    let home = sandbox.lifecycle.home.as_ref();
    let home_identity = home
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?
        .identity()
        .map_err(corrupt)?;
    let admitted = batch_receiver_admitted(
        &BatchReceiver {
            runtime_id: &dispatch.runtime_id,
            sandbox_id: &dispatch.receiver.sandbox_id,
            generation: dispatch.receiver.generation,
            boot_id: &dispatch.receiver.boot_id,
            home_identity: &dispatch.receiver.home_identity,
            payload_sha256: &dispatch.payload_sha256,
        },
        &AllowedReceiver {
            runtime_id: &target.original.runtime_id,
            sandbox_id: ctx.resource_id(),
            generation,
            original_boot: target.original.boot_id.as_deref(),
            home_identity: &home_identity,
        },
        |boot| lower_hex_32(boot.as_bytes()),
        |payload| lower_hex_64(payload.as_bytes()),
    );
    if admitted {
        Ok(())
    } else {
        Err(conflict())
    }
}
