use super::dispatch::{read_batch_dispatch, ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::{conflict, corrupt, read_target, ApplyError, ImageUpdateBatchDispatch};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_failure_write, image_rollback_failure, image_rollback_marker, ImageRollbackMarker,
};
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

// formal: blocked — Complete the outstanding request with the original image and failure. | Cross-crate request projection | Pass the actual target, request timestamps and publication time to image_failure_write, then retain the original TypedFailure. | store::sandbox_transactions::atomic_update::late_target_tests::settled_rollback::settled_rollback_commits_once_releases_for_pause_revive_update_and_recognizes_cand13_2_row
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
    let Some(request) = state.request.as_mut() else {
        return;
    };
    let Some(write) = image_failure_write(
        target_image,
        &request.target_version,
        request.started_at.is_some(),
        request.completed_at.is_some(),
        request.failed_at.is_some(),
        &failed_at,
        restored_image,
    ) else {
        return;
    };
    request
        .failure
        .get_or_insert_with(|| rollback_failure(cause));
    request.failed_at = Some(write.failed_at.into());
    state.observed_version = write.observed_image.into();
}

// formal: no decision — Own the class and detail selected by image_rollback_failure.
fn rollback_failure(cause: RollbackCause) -> TypedFailure {
    let failure = image_rollback_failure(cause);
    TypedFailure {
        class: failure.class.into(),
        detail: failure.detail.into(),
    }
}

/// Publish the failure while rollback is still in progress. A legacy marker
/// may already be present without the corresponding owner-visible failure.
// formal: blocked — Publish the first rollback failure or recognize a replay. | Cross-crate marker projection | Match the stored lease and request through image_rollback_marker, retaining the existing failure or deriving it from the cause. | store::sandbox_transactions::atomic_update::late_target_tests::rollback_marker::runtime_update_rollback_marker_publishes_failure_and_replays
pub(in crate::store::sandbox_transactions) fn prepare_rollback_marker(
    row: &Document,
    ctx: &OperationContext,
    cause: RollbackCause,
) -> Result<Option<Sandbox>, ApplyError> {
    let mut sandbox = super::read_sandbox(row).map_err(ApplyError::Domain)?;
    let Some(target_image) = sandbox.admitted_runtime_update_target() else {
        return Ok(None);
    };
    let target = read_target(row, ctx).map_err(ApplyError::Domain)?;
    if target_image != target.target_image {
        return Err(corrupt(
            "admitted runtime update request disagrees with target".into(),
        ));
    }
    let lease = sandbox.in_flight_operation().ok_or_else(conflict)?.clone();
    let request = sandbox.runtime_update_request().ok_or_else(conflict)?;
    let failure = match image_rollback_marker(lease.phase, request.failure.as_ref()) {
        ImageRollbackMarker::Keep => return Ok(None),
        ImageRollbackMarker::Record(saved) => saved.clone(),
        ImageRollbackMarker::RecordCause => rollback_failure(cause),
    };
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
        let target = read_target(row, ctx).map_err(ApplyError::Domain)?;
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            image_publication, image_terminal_parent, image_terminal_write, ImagePublication,
            ImageTerminalLeg, ImageTerminalParent,
        };
        if !image_terminal_parent(
            ImageTerminalParent {
                sandbox: current.id.as_str(),
                owner: current.owner.as_str(),
                revision: current.revision,
            },
            ImageTerminalParent {
                sandbox: next.id.as_str(),
                owner: next.owner.as_str(),
                revision: next.revision,
            },
            next.lifecycle.home == current.lifecycle.home,
            cma_core_store::rules::lower_hex_64(publication.receipt_sha256.as_bytes()),
        ) {
            return Err(conflict());
        }
        let plan = image_publication(publication.rollback.is_some(), next.status);
        let leg = match plan {
            Some(ImagePublication::Target) => {
                let dispatch = require_dispatch(row, TARGET_DISPATCH, publication.dispatch)?;
                require_active_runtime(next, &target.target_image, target.generation, &dispatch)?;
                ImageTerminalLeg::Target {
                    generation: target.generation,
                    image: &target.target_image,
                }
            }
            Some(ImagePublication::Restored | ImagePublication::Paused) => {
                let leg =
                    super::permits::read_rollback(row, &target, current)?.ok_or_else(conflict)?;
                if matches!(plan, Some(ImagePublication::Restored)) {
                    let dispatch = require_dispatch(row, ANCHOR_DISPATCH, publication.dispatch)?;
                    require_active_runtime(
                        next,
                        &target.original.runtime_version,
                        leg.generation,
                        &dispatch,
                    )?;
                    ImageTerminalLeg::Restored {
                        generation: leg.generation,
                        deadline: leg.deadline_at_ms,
                        original: &target.original.runtime_version,
                    }
                } else {
                    ImageTerminalLeg::Paused {
                        generation: leg.generation,
                        deadline: leg.deadline_at_ms,
                        original: &target.original.runtime_version,
                        runtime: &target.original.runtime_id,
                        dispatch_present: publication.dispatch.is_some(),
                        running: next.runtime.is_some(),
                    }
                }
            }
            None => return Err(conflict()),
        };
        let terminal = image_terminal_write(
            leg,
            next.retained_runtime_binding().map(super::image_binding),
            next.lifecycle.runtime_generation_high_water,
            next.pending_followup_update().is_some(),
        )
        .ok_or_else(conflict)?;
        let generation = terminal.generation;
        let actual_image = terminal.image.to_owned();
        let rollback_deadline = terminal.rollback_deadline;
        let anchor_deadline = terminal.anchor_deadline;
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
        fields.insert("runtime_image", actual_image.as_str());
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
            "actual_image": actual_image,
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

// formal: blocked — Emit the selected image event after the unconditional status event. | Cross-crate event projection | Pass both statuses, rollback and the actual image to cma_operation_runner::fenced_timeout::image_update_rules::image_update_event and construct the corresponding Sandbox events. | store::sandbox_transactions::atomic_update::terminal::terminal_event_tests::emits_target_bound_rotated_event_only_on_non_rollback_activation
fn image_update_terminal_events(
    from: SandboxStatus,
    to: SandboxStatus,
    next_runtime_version: Option<&str>,
    rollback: bool,
) -> Result<Vec<SandboxEventKind>, ApplyError> {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_update_event, ImageUpdateEvent,
    };
    let status = SandboxEventKind::StatusChanged { from, to };
    match image_update_event(from, to, rollback, next_runtime_version) {
        ImageUpdateEvent::StatusOnly => Ok(vec![status]),
        ImageUpdateEvent::Rotated(image) => Ok(vec![
            status,
            SandboxEventKind::Rotated {
                runtime_version: image.to_owned(),
            },
        ]),
        ImageUpdateEvent::MissingImage => Err(conflict()),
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

// formal: blocked — Match the published runtime against the admitted image, generation and dispatch. | Cross-crate binding projection | Pass the admitted image and generation, the exact receiver coordinates and the candidate runtime to cma_operation_runner::fenced_timeout::image_update_rules::active_image_binding. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack
fn require_active_runtime(
    next: &Sandbox,
    image: &str,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        active_image_binding, ReopenBinding,
    };
    let bound = next.runtime.as_ref().map(super::image_binding);
    let receiver = ReopenBinding {
        runtime: &dispatch.runtime_id,
        generation: dispatch.receiver.generation,
        boot: &dispatch.receiver.boot_id,
    };
    active_image_binding(image, generation, receiver, bound)
        .then_some(())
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
