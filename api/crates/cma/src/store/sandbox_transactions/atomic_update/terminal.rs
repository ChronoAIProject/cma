use super::dispatch::{read_batch_dispatch, ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::{conflict, corrupt, read_target, ApplyError, ImageUpdateBatchDispatch};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxStatus, TypedFailure};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct SettledImageUpdate {
    pub(crate) operation_id: String,
    pub(crate) request_id: String,
    pub(crate) target_image: String,
    pub(crate) original_image: String,
    pub(crate) actual_image: String,
    pub(crate) runtime_id: String,
    pub(crate) boot_id: Option<String>,
    pub(crate) origin_fence: u64,
    pub(crate) write_fence: u64,
    pub(crate) generation: u64,
    pub(crate) target_deadline_at_ms: i64,
    pub(crate) rollback_deadline_at_ms: Option<i64>,
    pub(crate) rollback: bool,
    pub(crate) receipt_sha256: String,
}

impl SettledImageUpdate {
    pub(crate) fn retry_target(&self) -> Option<&str> {
        self.rollback.then_some(self.target_image.as_str())
    }
}

pub(super) struct ImageUpdateTerminal<'a> {
    pub(super) next: &'a mut Sandbox,
    pub(super) dispatch: Option<&'a ImageUpdateBatchDispatch>,
    pub(super) receipt_sha256: &'a str,
    pub(super) companions: Document,
    pub(super) rollback: Option<(QuiescenceProof, RollbackCause)>,
}

fn record_rollback_failure(
    sandbox: &mut Sandbox,
    target_image: &str,
    restored_image: &str,
    cause: RollbackCause,
) {
    let Some(state) = sandbox.lifecycle.runtime_update.as_mut() else {
        return;
    };
    let Some(request) = state.request.as_mut().filter(|request| {
        request.target_version == target_image
            && request.started_at.is_some()
            && request.completed_at.is_none()
    }) else {
        return;
    };
    let (class, detail) = match cause {
        RollbackCause::EffectRefused => (
            "terminal_validation",
            "the runtime image update was refused",
        ),
        RollbackCause::Deadline => (
            "runtime_update_failed",
            "the runtime image update timed out",
        ),
    };
    request.failure.get_or_insert_with(|| TypedFailure {
        class: class.into(),
        detail: detail.into(),
    });
    state.observed_version = restored_image.into();
}

impl MongoSandboxStore {
    /// Return the terminal receipt qualified against this captured Sandbox.
    /// The persisted lease and B1 terminal fence keep older results from
    /// authorizing a retry while a successor owns the parent.
    pub(crate) async fn read_settled_image_update(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SettledImageUpdate>, SandboxStoreError> {
        if !matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Paused
        ) || sandbox.pending_followup_update().is_some()
        {
            return Ok(None);
        }
        let Some(lease) = sandbox
            .operation_lease()
            .filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
        else {
            return Ok(None);
        };
        let signed = |value, field| super::signed(value, field).map_err(SandboxStoreError::Corrupt);
        let fence = signed(lease.op_fence, "settled update fence")?;
        let phase = match lease.phase {
            OpExecPhase::Executing => "executing",
            OpExecPhase::FencingRollback => "fencing_rollback",
        };
        let Some(row) = self.sandboxes.find_one(doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "status": sandbox.status.as_str(),
            "revision": signed(sandbox.revision, "settled update revision")?,
            "op_lease.op_kind": "update_sandbox_image",
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": fence,
            "op_committed_phase": phase,
            "op_terminal_result.op_fence": fence,
            "op_image_update_result.operation_id": &lease.op_id,
            "op_image_update_result.origin_fence": signed(lease.originating_fence(), "settled update origin fence")?,
            "op_image_update_result.write_fence": fence,
            "op_image_update_result.rollback": lease.phase == OpExecPhase::FencingRollback,
        })
        .projection(doc! { "op_image_update_result": 1 })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let invalid = || SandboxStoreError::Corrupt("invalid settled image update".into());
        let result: SettledImageUpdate = bson::deserialize_from_document(
            row.get_document("op_image_update_result")
                .map_err(|_| invalid())?
                .clone(),
        )
        .map_err(|_| invalid())?;
        let runtime = sandbox.retained_runtime_binding().ok_or_else(invalid)?;
        let expected_image = if result.rollback {
            &result.original_image
        } else {
            &result.target_image
        };
        if result.request_id.is_empty()
            || result.operation_id != lease.op_id
            || result.write_fence != lease.op_fence
            || result.origin_fence != lease.originating_fence()
            || !crate::agent_lifecycle::valid_immutable_image(&result.target_image)
            || !crate::agent_lifecycle::valid_immutable_image(&result.original_image)
            || &result.actual_image != expected_image
            || result.actual_image != runtime.runtime_version
            || result.runtime_id != runtime.runtime_id
            || result.boot_id != runtime.boot_id
            || result.generation != sandbox.lifecycle.runtime_generation_high_water
            || result.target_deadline_at_ms != lease.deadline_at_ms
            || result.rollback != result.rollback_deadline_at_ms.is_some()
            || !super::valid_digest(&result.receipt_sha256)
        {
            return Err(invalid());
        }
        Ok(Some(result))
    }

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
        if let Some((_, cause)) = &publication.rollback {
            record_rollback_failure(
                next,
                &target.target_image,
                &target.original.runtime_version,
                *cause,
            );
            next.validate()
                .map_err(|error| corrupt(error.to_string()))?;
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
            "operation_id": &ctx.lease.op_id,
            "write_fence": super::signed(ctx.lease.op_fence, "image update write fence").map_err(corrupt)?,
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
    let fence = signed(ctx.lease.op_fence, "image update terminal fence")?;
    let generation = signed(generation, "image update generation")?;
    let phase = if rollback {
        "fencing_rollback"
    } else {
        "executing"
    };
    let mut replay = doc! {
        "_id": ctx.resource_id(),
        "op_lease.op_kind": "update_sandbox_image",
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_fence": fence,
        "op_lease.phase": phase,
        "op_terminal_result.op_fence": fence,
        "op_committed_phase": phase,
        "owner_epoch": signed(ctx.owner_epoch, "image update owner epoch")?,
        "status": status.name(),
        "runtime_generation": generation,
        "op_image_update_result.operation_id": &ctx.lease.op_id,
        "op_image_update_result.write_fence": fence,
        "op_image_update_result.origin_fence": signed(ctx.lease.originating_fence(), "image update origin fence")?,
        "op_image_update_result.generation": generation,
        "op_image_update_result.receipt_sha256": receipt,
        "op_image_update_result.rollback": rollback,
    };
    // Indexed equality locates the row. Expression equality checks each
    // whole field. The numeric type guards also require BSON integers.
    let mut exact = Vec::new();
    for (field, value) in &replay {
        let path = format!("${field}");
        if matches!(value, Bson::Int64(_)) {
            exact.push(doc! { "$in": [{ "$type": &path }, ["int", "long"]] });
        }
        exact.push(doc! { "$eq": [path, {"$literal": value.clone()}] });
    }
    replay.insert("$expr", doc! { "$and": exact });
    Ok(replay)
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
