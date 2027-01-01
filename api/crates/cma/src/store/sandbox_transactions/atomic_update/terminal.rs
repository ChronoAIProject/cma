use super::{
    conflict, corrupt, read_target, ApplyError, ImageUpdateBatchDispatch, IMAGE_UPDATE_READS,
};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxStore;
use cma_core_store::sandbox_transactions::image_update_batch::read_batch_dispatch;
use cma_core_store::sandbox_transactions::image_update_permits::read_rollback;
use cma_core_store::sandbox_transactions::operation_phase_rules::{update_parking, UpdateParking};
use cma_core_store::sandbox_transactions::recovery_pause::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxStatus, TypedFailure};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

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
    let failed_at = sandbox.updated_at.clone();
    let Some(state) = sandbox.lifecycle.runtime_update.as_mut() else {
        return;
    };
    let Some(request) = state.request.as_mut().filter(|request| {
        request.target_version == target_image
            && request.started_at.is_some()
            && !request.is_terminal()
    }) else {
        return;
    };
    request
        .failure
        .get_or_insert_with(|| rollback_failure(cause));
    request.failed_at = Some(failed_at);
    state.observed_version = restored_image.into();
}

fn rollback_failure(cause: RollbackCause) -> TypedFailure {
    let (class, detail) = match cause {
        RollbackCause::EffectRefused | RollbackCause::CreateCredentialExpiry => (
            "terminal_validation",
            "the runtime image update was refused",
        ),
        RollbackCause::Deadline => (
            "runtime_update_failed",
            "the runtime image update timed out",
        ),
    };
    TypedFailure {
        class: class.into(),
        detail: detail.into(),
    }
}

/// Publish the failure while rollback is still in progress. A legacy marker
/// may already be present without the corresponding owner-visible failure.
pub(in crate::store::sandbox_transactions) fn prepare_rollback_marker(
    row: &Document,
    ctx: &OperationContext,
    cause: RollbackCause,
) -> Result<Option<Sandbox>, ApplyError> {
    let mut sandbox = super::read_sandbox(row).map_err(ApplyError::Domain)?;
    let parking = update_parking(
        sandbox.admitted_runtime_update_target(),
        || {
            read_target(IMAGE_UPDATE_READS.immutable_image, row, ctx)
                .map(|target| target.target_image)
        },
        |admitted: &str, retained: String| admitted == retained,
        sandbox.in_flight_operation().map(|lease| lease.phase),
        sandbox
            .runtime_update_request()
            .map(|request| request.failure.as_ref()),
    )
    .map_err(ApplyError::Domain)?;
    let prior = match parking {
        UpdateParking::NotAdmitted | UpdateParking::AlreadyParked => return Ok(None),
        UpdateParking::Disagrees => {
            return Err(corrupt(
                "admitted runtime update request disagrees with target".into(),
            ));
        }
        UpdateParking::Conflict => return Err(conflict()),
        UpdateParking::Park(prior) => prior.cloned(),
    };
    let lease = sandbox.in_flight_operation().ok_or_else(conflict)?.clone();
    let failure = prior.unwrap_or_else(|| rollback_failure(cause));
    let at = layer2_core::now_rfc3339().max(sandbox.updated_at.clone());
    sandbox
        .park_failed_runtime_update(failure, &lease, at)
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(Some(sandbox))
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
        let target = read_target(IMAGE_UPDATE_READS.immutable_image, row, ctx)
            .map_err(ApplyError::Domain)?;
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
                let leg = read_rollback(row, &target, current)?.ok_or_else(conflict)?;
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
            if !cause.applies_to(ctx) {
                return Err(conflict());
            }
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
        let mut result = doc! {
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
        };
        if let Some(dispatch) = publication.dispatch {
            if let Some(pause) = current
                .retained_home_recovery()
                .and_then(|source| source.resume_pause.as_ref())
            {
                result.insert(
                    "recovery_pause",
                    super::pause_handoff::recovery_pause_identity(ctx, pause)?,
                );
                result.insert(
                    "owner_epoch",
                    super::signed(ctx.owner_epoch, "image update owner epoch").map_err(corrupt)?,
                );
                result.insert("dispatch_sha256", &dispatch.payload_sha256);
                if let Some((proof, cause)) = &publication.rollback {
                    result.insert(
                        "recovery_rollback_cause",
                        mongodb::bson::serialize_to_bson(cause)
                            .map_err(|error| corrupt(error.to_string()))?,
                    );
                    result.insert(
                        "recovery_rollback_proof",
                        mongodb::bson::serialize_to_bson(proof.observation())
                            .map_err(|error| corrupt(error.to_string()))?,
                    );
                }
            }
        }
        fields.insert("op_image_update_result", result);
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
        operation: &str,
        rollback: bool,
    ) -> Result<(), ApplyError> {
        crate::store::sandbox_usage::save::record_saved(self, session, next, current.revision)
            .await?;
        for kind in image_update_terminal_events(
            current.status,
            next.status,
            next.runtime
                .as_ref()
                .map(|runtime| runtime.runtime_version.as_str()),
            rollback,
        )? {
            crate::store::sandbox_events::append_in_transaction(
                self,
                session,
                &next.id,
                next.updated_at.clone(),
                kind,
            )
            .await?;
        }
        if let Some(sink) = &self.notice_publication {
            sink.stage(
                session,
                cma_core_store::notice_publication::NoticePublication::RuntimeUpdate {
                    before: current,
                    after: next,
                    operation,
                    rollback,
                },
            )
            .await
            .map_err(ApplyError::Driver)?;
        }
        Ok(())
    }
}

fn image_update_terminal_events(
    from: SandboxStatus,
    to: SandboxStatus,
    next_runtime_version: Option<&str>,
    rollback: bool,
) -> Result<Vec<SandboxEventKind>, ApplyError> {
    let mut events = vec![SandboxEventKind::StatusChanged { from, to }];
    if !rollback && from == SandboxStatus::Rotating && to == SandboxStatus::Active {
        let runtime_version = next_runtime_version
            .filter(|version| !version.is_empty())
            .ok_or_else(conflict)?;
        events.push(SandboxEventKind::Rotated {
            runtime_version: runtime_version.to_owned(),
        });
    }
    Ok(events)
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

#[cfg(test)]
mod terminal_event_tests {
    use super::image_update_terminal_events;
    use layer2_core::sandbox::{SandboxEventKind, SandboxStatus};

    #[test]
    fn emits_target_bound_rotated_event_only_on_non_rollback_activation() {
        let target = format!("localhost:5000/cma-runtime@sha256:{}", "b".repeat(64));
        let original = format!("localhost:5000/cma-runtime@sha256:{}", "a".repeat(64));

        let success = image_update_terminal_events(
            SandboxStatus::Rotating,
            SandboxStatus::Active,
            Some(&target),
            false,
        )
        .unwrap();
        assert_eq!(
            success,
            vec![
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Rotating,
                    to: SandboxStatus::Active,
                },
                SandboxEventKind::Rotated {
                    runtime_version: target,
                },
            ]
        );

        let rolled_active = image_update_terminal_events(
            SandboxStatus::Rotating,
            SandboxStatus::Active,
            Some(&original),
            true,
        )
        .unwrap();
        assert_eq!(
            rolled_active,
            vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Rotating,
                to: SandboxStatus::Active,
            }]
        );

        let rolled_paused = image_update_terminal_events(
            SandboxStatus::Rotating,
            SandboxStatus::Paused,
            None,
            true,
        )
        .unwrap();
        assert_eq!(
            rolled_paused,
            vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Rotating,
                to: SandboxStatus::Paused,
            }]
        );

        assert!(image_update_terminal_events(
            SandboxStatus::Rotating,
            SandboxStatus::Active,
            None,
            false,
        )
        .is_err());
        assert!(image_update_terminal_events(
            SandboxStatus::Rotating,
            SandboxStatus::Active,
            Some(""),
            false,
        )
        .is_err());
    }
}
