//! Publish the end of a numbered image update.

use super::image_update_batch::{read_batch_dispatch, ImageUpdateBatchDispatch};
use super::image_update_permits::{read_rollback, read_target, ImageUpdateReads};
use super::image_update_terminal_rules::{
    active_runtime_admitted, end_generation_settled, ended_phase, first_failure, later_time,
    paused_runtime_admitted, reported_image, request_fails, resumed_pause, update_end,
    update_end_follows, update_failure, used_dispatch, EndRow, EndedRequest, EndedRuntime,
    RetainedImage, UpdateEnd, UpdateFailure, UsedReceiver,
};
use super::operation_completion::SandboxTerminalWrite;
use super::operation_phase::{SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::{update_parking, UpdateParking};
use super::recovery_pause::{
    literal_kind, recovery_pause_identity, ANCHOR_DISPATCH, TARGET_DISPATCH,
};
use super::recovery_pause_rules::literal_needs_integer;
use super::{conflict, corrupt, ApplyError};
use crate::notice_publication::NoticePublication;
use crate::sandbox_storage::signed;
use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxEvent, SandboxEventKind, SandboxHome, SandboxStatus,
    TypedFailure,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, serialize_to_bson, Document};
use mongodb::ClientSession;

/// Everything that one end of an image update publishes.
pub struct ImageUpdateTerminal<'a> {
    pub next: &'a mut Sandbox,
    pub dispatch: Option<&'a ImageUpdateBatchDispatch>,
    pub receipt_sha256: &'a str,
    pub companions: Document,
    pub rollback: Option<(QuiescenceProof, RollbackCause)>,
}

#[doc(hidden)]
// formal: blocked — Fail the open request of the rolled back target and name the restored image. | Sandbox aggregate | Decided by sandbox_transactions::image_update_terminal_rules::request_fails and sandbox_transactions::image_update_terminal_rules::first_failure. | image_update_terminal::only_the_open_request_of_the_target_fails
pub fn record_rollback_failure(
    sandbox: &mut Sandbox,
    target_image: &str,
    restored_image: &str,
    cause: RollbackCause,
) {
    let failed_at = sandbox.updated_at.clone();
    let Some(state) = sandbox.lifecycle.runtime_update.as_mut() else {
        return;
    };
    let recorded = state.request.as_ref().map(|request| EndedRequest {
        target: &request.target_version,
        started: request.started_at.as_ref(),
        completed: request.completed_at.as_ref(),
        failed: request.failed_at.as_ref(),
    });
    if !request_fails(target_image, recorded) {
        return;
    }
    let Some(request) = state.request.as_mut() else {
        return;
    };
    let failure = first_failure(request.failure.take(), rollback_failure(cause));
    request.failure = Some(failure);
    request.failed_at = Some(failed_at);
    state.observed_version = restored_image.into();
}

#[doc(hidden)]
// formal: core — Write the failure that the owner of the Sandbox reads. | sandbox_transactions::image_update_terminal_rules::update_failure
pub fn rollback_failure(cause: RollbackCause) -> TypedFailure {
    let (class, detail) = match update_failure(cause) {
        UpdateFailure::Refused => (
            "terminal_validation",
            "the runtime image update was refused",
        ),
        UpdateFailure::TimedOut => (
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
// formal: blocked — Park the admitted update with its first failure, at the later of the clock and the last change. | Sandbox aggregate, BSON and clock | Decided by sandbox_transactions::operation_phase_rules::update_parking, sandbox_transactions::image_update_terminal_rules::first_failure and sandbox_transactions::image_update_terminal_rules::later_time. | image_update_terminal::a_parked_update_keeps_its_first_failure
pub fn prepare_rollback_marker(
    reads: &ImageUpdateReads,
    row: &Document,
    ctx: &OperationContext,
    cause: RollbackCause,
) -> Result<Option<Sandbox>, ApplyError> {
    let mut sandbox = (reads.decode_sandbox)(row).map_err(ApplyError::Domain)?;
    let parking = update_parking(
        sandbox.admitted_runtime_update_target(),
        || read_target(reads.immutable_image, row, ctx).map(|target| target.target_image),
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
                "admitted runtime update request disagrees with target",
            ));
        }
        UpdateParking::Conflict => return Err(conflict()),
        UpdateParking::Park(prior) => prior.cloned(),
    };
    let lease = sandbox.in_flight_operation().ok_or_else(conflict)?.clone();
    let failure = first_failure(prior, rollback_failure(cause));
    let now = layer2_core::now_rfc3339();
    let at = later_time(&now, &sandbox.updated_at).to_owned();
    sandbox
        .park_failed_runtime_update(failure, &lease, at)
        .map_err(corrupt)?;
    Ok(Some(sandbox))
}

// formal: no decision — Borrow what an end must keep or count.
fn end_row(sandbox: &Sandbox) -> EndRow<'_, Option<Box<SandboxHome>>> {
    EndRow {
        id: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        home: &sandbox.lifecycle.home,
        revision: sandbox.revision,
    }
}

impl<S: SandboxPhaseStore> SandboxPhases<'_, S> {
    /// Prepare the last write of an image update and name the deadline of a restarted original.
    // formal: blocked — Judge the row, the batch and the runtime of this end, then prepare its write and its receipt. | Sandbox aggregate and BSON | Decided by sandbox_transactions::image_update_terminal_rules::update_end_follows, sandbox_transactions::image_update_terminal_rules::update_end, sandbox_transactions::image_update_terminal_rules::end_generation_settled and sandbox_transactions::image_update_terminal_rules::resumed_pause. | image_update_terminal::each_end_publishes_its_own_runtime
    pub fn prepare_image_update_terminal(
        &self,
        reads: &ImageUpdateReads,
        ctx: &OperationContext,
        row: &Document,
        current: &Sandbox,
        publication: ImageUpdateTerminal<'_>,
    ) -> Result<(SandboxTerminalWrite, Option<i64>), ApplyError> {
        let next = publication.next;
        let target = read_target(reads.immutable_image, row, ctx).map_err(ApplyError::Domain)?;
        if !update_end_follows(
            publication.receipt_sha256.as_bytes(),
            &end_row(current),
            &end_row(next),
            |next, current| next == current,
        ) {
            return Err(conflict());
        }
        let rolled_back = publication.rollback.is_some();
        let end = update_end(publication.rollback, next.status).ok_or_else(conflict)?;
        let (generation, rollback_deadline, anchor_deadline, rollback) = match end {
            UpdateEnd::Target => {
                let dispatch = require_dispatch(row, TARGET_DISPATCH, publication.dispatch)?;
                require_active_runtime(next, &target.target_image, target.generation, &dispatch)?;
                (target.generation, None, None, None)
            }
            UpdateEnd::Original(authority) => {
                let leg = read_rollback(row, &target, current)?.ok_or_else(conflict)?;
                let dispatch = require_dispatch(row, ANCHOR_DISPATCH, publication.dispatch)?;
                let image = &target.original.runtime_version;
                require_active_runtime(next, image, leg.generation, &dispatch)?;
                let deadline = Some(leg.deadline_at_ms);
                (leg.generation, deadline, deadline, Some(authority))
            }
            UpdateEnd::Paused(authority) => {
                let leg = read_rollback(row, &target, current)?.ok_or_else(conflict)?;
                require_paused_runtime(next, &target.original, publication.dispatch)?;
                let deadline = Some(leg.deadline_at_ms);
                (leg.generation, deadline, None, Some(authority))
            }
        };
        if !end_generation_settled(
            next.lifecycle.runtime_generation_high_water,
            generation,
            next.pending_followup_update(),
        ) {
            return Err(conflict());
        }
        if let Some((_, cause)) = &rollback {
            if !cause.applies_to(ctx) {
                return Err(conflict());
            }
            record_rollback_failure(
                next,
                &target.target_image,
                &target.original.runtime_version,
                *cause,
            );
            next.validate().map_err(corrupt)?;
        }
        let mut fields = self
            .store
            .replacement_fields(next)
            .map_err(ApplyError::Domain)?;
        fields.remove("pending_followup_update");
        let runtime = next.retained_runtime_binding().ok_or_else(conflict)?;
        fields.insert("runtime_image", &runtime.runtime_version);
        fields.insert(
            "runtime_generation",
            signed(generation, "image update terminal generation").map_err(corrupt)?,
        );
        let mut result = doc! {
            "request_id": &target.request_id,
            "operation_id": &ctx.lease.op_id,
            "write_fence": signed(ctx.lease.op_fence, "image update write fence").map_err(corrupt)?,
            "target_image": &target.target_image,
            "original_image": &target.original.runtime_version,
            "actual_image": &runtime.runtime_version,
            "runtime_id": &runtime.runtime_id,
            "boot_id": &runtime.boot_id,
            "origin_fence": signed(ctx.lease.originating_fence(), "image update origin fence").map_err(corrupt)?,
            "generation": signed(generation, "image update terminal generation").map_err(corrupt)?,
            "target_deadline_at_ms": ctx.lease.deadline_at_ms,
            "rollback_deadline_at_ms": rollback_deadline,
            "rollback": rolled_back,
            "receipt_sha256": publication.receipt_sha256,
        };
        let interrupted = current
            .retained_home_recovery()
            .and_then(|source| source.resume_pause.as_ref());
        if let Some((dispatch, pause)) = resumed_pause(publication.dispatch, interrupted) {
            result.insert("recovery_pause", recovery_pause_identity(ctx, pause)?);
            result.insert(
                "owner_epoch",
                signed(ctx.owner_epoch, "image update owner epoch").map_err(corrupt)?,
            );
            result.insert("dispatch_sha256", &dispatch.payload_sha256);
            if let Some((proof, cause)) = &rollback {
                result.insert(
                    "recovery_rollback_cause",
                    serialize_to_bson(cause).map_err(corrupt)?,
                );
                result.insert(
                    "recovery_rollback_proof",
                    serialize_to_bson(proof.observation()).map_err(corrupt)?,
                );
            }
        }
        fields.insert("op_image_update_result", result);
        let mutation =
            doc! {"$set": fields, "$unset": {"rollback_image": "", "pending_followup_update": ""}};
        let write = match rollback {
            Some((proof, cause)) => {
                self.prepare_phase_r(ctx, proof, cause, mutation, publication.companions)
            }
            None => self.prepare_phase_c(ctx, mutation, publication.companions),
        }
        .map_err(ApplyError::Domain)?;
        Ok((write, anchor_deadline))
    }

    /// Record the usage, the events and the notice of a published end in the same transaction.
    // formal: blocked — Save the usage of the new revision, append each event in its order, then stage the notice. | MongoDB session | No choice here. image_update_terminal_events names the events. | image_update_terminal::the_notice_follows_the_last_event
    pub async fn append_image_update_status(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        next: &Sandbox,
        operation: &str,
        rolled_back: bool,
        calls: &UpdateStatusCalls<S>,
    ) -> Result<(), ApplyError> {
        self.store
            .record_saved(session, next, current.revision)
            .await?;
        let running = next
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_version.as_str());
        let events =
            image_update_terminal_events(current.status, next.status, running, rolled_back)?;
        for kind in events {
            let at = next.updated_at.clone();
            (calls.append_event)(self.store, session, &next.id, at, kind).await?;
        }
        let notice = NoticePublication::RuntimeUpdate {
            before: current,
            after: next,
            operation,
            rollback: rolled_back,
        };
        (calls.stage_notice)(self.store, session, notice).await
    }
}

/// The records of a published end that belong to other owners. They are
/// written in the running transaction, each event before the notice.
pub struct UpdateStatusCalls<S> {
    pub append_event: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b SandboxId,
        String,
        SandboxEventKind,
    ) -> BoxFuture<'b, Result<SandboxEvent, ApplyError>>,
    pub stage_notice: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        NoticePublication<'b>,
    ) -> BoxFuture<'b, Result<(), ApplyError>>,
}

#[doc(hidden)]
// formal: core — Report the change of status, and the new image of a finished update. | sandbox_transactions::image_update_terminal_rules::reported_image
pub fn image_update_terminal_events(
    from: SandboxStatus,
    to: SandboxStatus,
    next_runtime_version: Option<&str>,
    rollback: bool,
) -> Result<Vec<SandboxEventKind>, ApplyError> {
    let mut events = vec![SandboxEventKind::StatusChanged { from, to }];
    let image = reported_image(from, to, next_runtime_version, rollback).map_err(|_| conflict())?;
    if let Some(runtime_version) = image {
        events.push(SandboxEventKind::Rotated {
            runtime_version: runtime_version.to_owned(),
        });
    }
    Ok(events)
}

// formal: core — Take the stored batch of one leg only when it is the one that was sent. | sandbox_transactions::image_update_terminal_rules::used_dispatch
pub fn require_dispatch(
    row: &Document,
    field: &str,
    used: Option<&ImageUpdateBatchDispatch>,
) -> Result<ImageUpdateBatchDispatch, ApplyError> {
    let stored = read_batch_dispatch(row, field)?;
    used_dispatch(stored, used, |stored, used| stored == used).ok_or_else(conflict)
}

/// Name the row that already holds exactly this end.
// formal: blocked — Compare every field of the recorded end, and require a stored integer for each number. | BSON | Decided by sandbox_transactions::image_update_terminal_rules::ended_phase and sandbox_transactions::recovery_pause_rules::literal_needs_integer. | image_update_terminal::a_replay_names_every_field_of_its_end
pub fn image_update_replay(
    ctx: &OperationContext,
    status: SandboxStatus,
    receipt: &str,
    generation: u64,
    rollback: bool,
) -> Result<Document, SandboxStoreError> {
    let signed = |value, field| signed(value, field).map_err(SandboxStoreError::Corrupt);
    let fence = signed(ctx.lease.op_fence, "image update terminal fence")?;
    let generation = signed(generation, "image update generation")?;
    let phase = serialize_to_bson(&ended_phase(rollback))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let mut replay = doc! {
        "_id": ctx.resource_id(),
        "op_lease.op_kind": "update_sandbox_image",
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_fence": fence,
        "op_lease.phase": phase.clone(),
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
        if literal_needs_integer(literal_kind(value)) {
            exact.push(doc! { "$in": [{ "$type": &path }, ["int", "long"]] });
        }
        exact.push(doc! { "$eq": [path, {"$literal": value.clone()}] });
    }
    replay.insert("$expr", doc! { "$and": exact });
    Ok(replay)
}

// formal: core — Compare the running runtime with the leg and with the receiver of its batch. | sandbox_transactions::image_update_terminal_rules::active_runtime_admitted
fn require_active_runtime(
    next: &Sandbox,
    image: &str,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    let runtime = next.runtime.as_ref().map(|runtime| EndedRuntime {
        id: &runtime.runtime_id,
        image: &runtime.runtime_version,
        generation: runtime.provision_generation,
        boot: runtime.boot_id.as_deref(),
    });
    let receiver = UsedReceiver {
        runtime_id: &dispatch.runtime_id,
        generation: dispatch.receiver.generation,
        boot_id: &dispatch.receiver.boot_id,
    };
    if active_runtime_admitted(runtime, image, generation, &receiver) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: core — Compare the retained runtime of a Paused Sandbox with the original. | sandbox_transactions::image_update_terminal_rules::paused_runtime_admitted
fn require_paused_runtime(
    next: &Sandbox,
    original: &RuntimeBinding,
    dispatch: Option<&ImageUpdateBatchDispatch>,
) -> Result<(), ApplyError> {
    let retained = next.retained_runtime_binding().map(retained_image);
    if paused_runtime_admitted(
        dispatch,
        next.runtime.as_ref(),
        retained,
        &retained_image(original),
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: no decision — Borrow the identity and the image of one runtime.
fn retained_image(runtime: &RuntimeBinding) -> RetainedImage<'_> {
    RetainedImage {
        id: &runtime.runtime_id,
        image: &runtime.runtime_version,
    }
}
