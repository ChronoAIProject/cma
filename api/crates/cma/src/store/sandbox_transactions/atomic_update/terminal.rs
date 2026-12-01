use super::dispatch::{read_batch_dispatch, ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::{conflict, corrupt, read_target, ApplyError, ImageUpdateBatchDispatch};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

pub(super) struct ImageUpdateTerminal<'a> {
    pub(super) next: &'a Sandbox,
    pub(super) dispatch: Option<&'a ImageUpdateBatchDispatch>,
    pub(super) receipt_sha256: &'a str,
    pub(super) companions: Document,
    pub(super) rollback: Option<(QuiescenceProof, RollbackCause)>,
}

impl MongoSandboxStore {
    pub(super) fn prepare_image_update_terminal(
        &self,
        ctx: &OperationContext,
        row: &Document,
        current: &Sandbox,
        publication: ImageUpdateTerminal<'_>,
    ) -> Result<(SandboxTerminalWrite, Option<i64>), ApplyError> {
        let next = publication.next;
        let target = read_target(row, ctx).map_err(ApplyError::Domain)?;
        if !super::valid_digest(publication.receipt_sha256)
            || next.id != current.id
            || next.owner != current.owner
            || next.lifecycle.home != current.lifecycle.home
            || next.revision != current.revision.checked_add(1).ok_or_else(conflict)?
        {
            return Err(conflict());
        }
        let mut anchor_deadline = None;
        let mut rollback_deadline = None;
        let generation = match (publication.rollback.is_some(), next.status) {
            (false, SandboxStatus::Active) => {
                let dispatch = require_dispatch(row, TARGET_DISPATCH, publication.dispatch)?;
                require_active_runtime(next, &target.target_image, target.generation, &dispatch)?;
                target.generation
            }
            (true, SandboxStatus::Active | SandboxStatus::Paused) => {
                let leg = super::permits::read_rollback(row, &target)?.ok_or_else(conflict)?;
                rollback_deadline = Some(leg.deadline_at_ms);
                if next.status == SandboxStatus::Active {
                    let dispatch = require_dispatch(row, ANCHOR_DISPATCH, publication.dispatch)?;
                    require_active_runtime(
                        next,
                        &target.original.runtime_version,
                        leg.generation,
                        &dispatch,
                    )?;
                    anchor_deadline = Some(leg.deadline_at_ms);
                } else if publication.dispatch.is_some()
                    || next.runtime.is_some()
                    || next.retained_runtime_binding().is_none_or(|runtime| {
                        runtime.runtime_version != target.original.runtime_version
                            || runtime.runtime_id != target.original.runtime_id
                    })
                {
                    return Err(conflict());
                }
                leg.generation
            }
            _ => return Err(conflict()),
        };
        if next.lifecycle.runtime_generation_high_water != generation
            || next.pending_followup_update().is_some()
        {
            return Err(conflict());
        }
        let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
        fields.remove("pending_followup_update");
        let runtime = next.retained_runtime_binding().ok_or_else(conflict)?;
        fields.insert("runtime_image", &runtime.runtime_version);
        fields.insert(
            "runtime_generation",
            super::signed(generation, "image update terminal generation").map_err(corrupt)?,
        );
        fields.insert("op_image_update_result", doc! {
            "request_id": &target.request_id,
            "target_image": &target.target_image,
            "original_image": &target.original.runtime_version,
            "actual_image": &runtime.runtime_version,
            "runtime_id": &runtime.runtime_id,
            "boot_id": &runtime.boot_id,
            "origin_fence": super::signed(ctx.lease.originating_fence(), "image update origin fence").map_err(corrupt)?,
            "generation": super::signed(generation, "image update terminal generation").map_err(corrupt)?,
            "target_deadline_at_ms": ctx.lease.deadline_at_ms,
            "rollback_deadline_at_ms": rollback_deadline,
            "rollback": publication.rollback.is_some(),
            "receipt_sha256": publication.receipt_sha256,
        });
        let mutation =
            doc! {"$set": fields, "$unset": {"rollback_image": "", "pending_followup_update": ""}};
        let phases = self.sandbox_phases("rotating");
        let write = match publication.rollback {
            Some((proof, cause)) => {
                phases.prepare_phase_r(ctx, proof, cause, mutation, publication.companions)
            }
            None => phases.prepare_phase_c(ctx, mutation, publication.companions),
        }
        .map_err(ApplyError::Domain)?;
        Ok((write, anchor_deadline))
    }

    pub(super) async fn append_image_update_status(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        next: &Sandbox,
    ) -> Result<(), ApplyError> {
        crate::store::sandbox_usage::save::record_saved(self, session, next, current.revision)
            .await?;
        crate::store::sandbox_events::append_in_transaction(
            self,
            session,
            &next.id,
            next.updated_at.clone(),
            SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            },
        )
        .await?;
        Ok(())
    }
}

pub(super) fn require_dispatch(
    row: &Document,
    field: &str,
    used: Option<&ImageUpdateBatchDispatch>,
) -> Result<ImageUpdateBatchDispatch, ApplyError> {
    read_batch_dispatch(row, field)?
        .filter(|stored| Some(stored) == used)
        .ok_or_else(conflict)
}

pub(super) fn image_update_replay(
    ctx: &OperationContext,
    status: SandboxStatus,
    receipt: &str,
    generation: u64,
    rollback: bool,
) -> Result<Document, SandboxStoreError> {
    let signed = |value, field| super::signed(value, field).map_err(SandboxStoreError::Corrupt);
    Ok(doc! {
        "_id": ctx.resource_id(),
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_fence": signed(ctx.lease.op_fence, "image update terminal fence")?,
        "owner_epoch": signed(ctx.owner_epoch, "image update owner epoch")?,
        "status": status.name(),
        "op_image_update_result.origin_fence": signed(ctx.lease.originating_fence(), "image update origin fence")?,
        "op_image_update_result.generation": signed(generation, "image update generation")?,
        "op_image_update_result.receipt_sha256": receipt,
        "op_image_update_result.rollback": rollback,
    })
}

fn require_active_runtime(
    next: &Sandbox,
    image: &str,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    next.runtime
        .as_ref()
        .filter(|runtime| {
            runtime.runtime_version == image
                && runtime.runtime_id == dispatch.runtime_id
                && runtime.provision_generation == Some(generation)
                && dispatch.receiver.generation == generation
                && runtime.boot_id.as_ref() == Some(&dispatch.receiver.boot_id)
        })
        .map(|_| ())
        .ok_or_else(conflict)
}
