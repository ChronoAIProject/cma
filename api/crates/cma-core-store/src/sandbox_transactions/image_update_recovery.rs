//! Reserve the return of an image update and admit work on its unpublished source.

use super::image_update_batch_rules::{record_step, RecordStep};
use super::image_update_permits::{
    finish_image_update_write, read_rollback, read_target, ImageUpdateReads, ImageUpdateRollback,
    ImageUpdateTarget, ImageUpdateTargetFinality,
};
use super::image_update_recovery_rules::{
    anchor_rollback_deadline_ms, image_return_admitted, quiescence_admitted, return_with_original,
    returns_image, unpublished_claim, unpublished_source_admitted, QuiescenceOperation,
    RecordedClaim, ReturnRefusal, UnpublishedSource,
};
use super::operation_phase_rules::{confirmed_transition, fence_refusal, marker_receipt};
use super::phase_write::{store_error, unavailable};
use super::receiver_incarnation_rules::reserved_generation;
use super::{conflict, corrupt, ApplyError};
use crate::guarded::{check_fence, lifecycle_admission_filter, transition_with_fence_where};
use crate::retained_provider_readback::revive_readback::executing_before_deadline;
use crate::transaction_terminal::publication::start_transaction;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, ProviderObjectVersion, QuiescenceProof,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::agent_sandbox::NativePoolClaim;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

const ROLLBACK: &str = "op_image_update_rollback";

// formal: core — Name the exact row of the executing update that ends its unpublished source. | BSON filter builders | operation_phase_filter names the attempt and the lease, and the server clock ends it. | sandbox_transactions::image_update_recovery_rules::quiescence_admitted
pub fn recovery_quiescence_filter(
    ctx: &OperationContext,
    current: &Sandbox,
    revision: Document,
) -> Result<Document, SandboxStoreError> {
    let operation = QuiescenceOperation {
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        sandbox_id: ctx.sandbox_id.as_str(),
        origin_fence: ctx.lease.originating_fence(),
    };
    let incumbent = current
        .in_flight_operation()
        .map(|lease| lease.originating_fence());
    if !quiescence_admitted(&operation, current.id.as_str(), incumbent) {
        return Err(SandboxStoreError::Conflict);
    }
    let authority = operation_phase_filter("rotating", ctx, OpExecPhase::Executing, true)?;
    lifecycle_admission_filter(
        current.id.as_str(),
        Some(ctx.lease.op_fence),
        "rotating",
        doc! {"$and": [revision, authority, executing_before_deadline()]},
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: no decision — Borrow the recorded identity of one claim.
fn recorded(
    claim: &NativePoolClaim,
) -> RecordedClaim<'_, layer3_adapter::agent_sandbox::NativePoolClaimRequest> {
    RecordedClaim {
        uid: &claim.uid,
        request: &claim.request,
        name: &claim.name,
        sandbox_name: claim.sandbox_name.as_deref(),
    }
}

// formal: core — Compare the recovery, the runtime and the three records of the claim. | Sandbox aggregate | The recovery validates itself against its Sandbox. A missing record is no source. | sandbox_transactions::image_update_recovery_rules::unpublished_source_admitted
pub fn unpublished_source_open(
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    operation_id: &str,
    claim: &ProviderObjectVersion,
) -> bool {
    let recovery = sandbox.lifecycle.unpublished_recovery.as_deref();
    let home = sandbox.lifecycle.home.as_deref();
    let attachment = home.and_then(|home| home.attachment());
    let authority = attachment
        .as_ref()
        .and_then(|attachment| attachment.receipt.native_authority.as_ref());
    let source = recovery
        .zip(home.and_then(|home| home.retained_native_claim()))
        .zip(authority)
        .map(|((recovery, claim), authority)| UnpublishedSource {
            recovery_operation: &recovery.operation_id,
            has_runtime: sandbox.runtime.is_some(),
            claim: recorded(claim),
            claim_version: &claim.resource_version,
            authority: recorded(&authority.claim),
        });
    unpublished_source_admitted(
        source.as_ref(),
        operation_id,
        claim,
        || recovery.is_some_and(|recovery| recovery.validate_for(sandbox).is_ok()),
        || sandbox.lifecycle.suspended_runtime.as_deref() == Some(&target.original),
        |claimed, recorded| claimed == recorded,
        || {
            let identity = attachment
                .as_ref()
                .and_then(|attachment| attachment.identity().ok());
            identity.as_deref() == recovery.map(|recovery| recovery.proof.home_identity.as_str())
        },
    )
}

impl CoreStore {
    /// Admit pre-launch provider work for an unpublished native source. Provider
    /// effects still require current custody and their own fresh evidence.
    // formal: blocked — Read the unlaunched source only for the claim of this update. | MongoDB driver | Decided by sandbox_transactions::image_update_recovery_rules::unpublished_claim. | image_update_recovery::another_operation_reads_no_return
    pub async fn admits_unpublished_image_update_provider(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let sandbox_id = ctx.sandbox_id.as_str();
        let target = &ctx.quiescence_target;
        let Some(claim) = unpublished_claim(ctx.lease.op_kind, target, sandbox_id) else {
            return Ok(false);
        };
        let source = self.read_image_update_unlaunched_source(reads, ctx).await?;
        Ok(source.is_some_and(|(sandbox, target, _)| {
            unpublished_source_open(&sandbox, &target, &ctx.lease.op_id, claim)
        }))
    }

    /// Reserve the original-image boot once under the rollback of the update.
    // formal: blocked — Judge the exact held row inside the open transaction, then store at most one return. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_recovery_rules::image_return_admitted, sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::image_update_batch_rules::record_step, sandbox_transactions::operation_phase_rules::confirmed_transition and sandbox_transactions::operation_phase_rules::marker_receipt. | image_update_recovery::another_operation_reads_no_return
    pub async fn image_update_return_in(
        &self,
        reads: ImageUpdateReads,
        session: &mut ClientSession,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        target_finality: ImageUpdateTargetFinality,
        now_ms: i64,
    ) -> Result<Confirmed<ImageUpdateRollback>, ApplyError> {
        if !image_return_admitted(ctx.lease.op_kind, ctx.lease.phase, || proof.matches(ctx)) {
            return Err(conflict());
        }
        let sandboxes = self.sandboxes();
        let id = ctx.resource_id();
        let fence = check_fence(&sandboxes, session, id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let held = operation_phase_filter("rotating", ctx, OpExecPhase::FencingRollback, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = sandboxes
            .find_one(held.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let (proposed, stored) = proposed_return(reads, ctx, &row, target_finality, now_ms)?;
        let finality = stored.as_ref().map(|leg| &leg.target_finality);
        let step = record_step(
            finality,
            &proposed.target_finality,
            ImageUpdateTargetFinality::is_same,
        );
        match (step, stored) {
            (RecordStep::Confirm, Some(stored)) => Ok(Confirmed::Replayed(stored)),
            (RecordStep::Confirm | RecordStep::Supersede, _) => Err(conflict()),
            (RecordStep::Record, _) => {
                let encoded = bson::serialize_to_document(&proposed).map_err(corrupt)?;
                let outcome = transition_with_fence_where(
                    &sandboxes,
                    session,
                    id,
                    ctx.lease.op_fence,
                    "rotating",
                    doc! {"$and": [held, {ROLLBACK: {"$exists": false}}]},
                    doc! {"$set": {ROLLBACK: encoded}},
                )
                .await?;
                Ok(marker_receipt(confirmed_transition(outcome), proposed))
            }
        }
    }

    /// An uncertain or rejected reservation cannot authorize a provider call.
    /// A retry reads the same generation and absolute deadline from Mongo.
    // formal: blocked — Read the clock of the database, then store the return in one transaction. | MongoDB driver | No choice here. finish_image_update_write decides the commit. | image_update_recovery::an_unanswered_return_is_unavailable
    pub async fn reserve_anchored_image_rollback(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        target_finality: ImageUpdateTargetFinality,
    ) -> Result<Confirmed<ImageUpdateRollback>, SandboxStoreError> {
        let now_ms = self.server_time_ms().await?;
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .image_update_return_in(reads, &mut session, ctx, proof, target_finality, now_ms)
            .await;
        finish_image_update_write(&mut session, staged).await
    }

    // formal: blocked — Read the stored return of the row that this rollback still holds. | MongoDB driver | Decided by sandbox_transactions::image_update_recovery_rules::returns_image. | image_update_recovery::another_operation_reads_no_return
    pub async fn read_anchored_image_rollback(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateRollback>, SandboxStoreError> {
        if !returns_image(ctx.lease.op_kind, ctx.lease.phase) {
            return Err(SandboxStoreError::Conflict);
        }
        let held = operation_phase_filter("rotating", ctx, OpExecPhase::FencingRollback, true)?;
        let row = self.read_majority(held).await?;
        let row = row.ok_or(SandboxStoreError::Conflict)?;
        stored_return(reads, ctx, &row).map_err(store_error)
    }
}

// formal: blocked — Judge the end of the target, then build the return with the next generation and its deadline. | BSON decoder and Sandbox aggregate | Decided by sandbox_transactions::receiver_incarnation_rules::reserved_generation and sandbox_transactions::image_update_recovery_rules::anchor_rollback_deadline_ms. | image_update_recovery::a_return_follows_the_ended_target
pub fn proposed_return(
    reads: ImageUpdateReads,
    ctx: &OperationContext,
    row: &Document,
    target_finality: ImageUpdateTargetFinality,
    now_ms: i64,
) -> Result<(ImageUpdateRollback, Option<ImageUpdateRollback>), ApplyError> {
    let target = read_target(reads.immutable_image, row, ctx).map_err(ApplyError::Domain)?;
    let generation = reserved_generation(ctx.lease.op_kind, ctx.lease.phase, target.generation)
        .ok_or_else(conflict)?;
    let sandbox = (reads.decode_sandbox)(row).map_err(ApplyError::Domain)?;
    let source = target.original_provider_generation(&sandbox)?;
    if !target_finality.ends(row, &target, source)? {
        return Err(conflict());
    }
    let deadline_at_ms = anchor_rollback_deadline_ms(now_ms, ctx.lease.deadline_at_ms);
    let proposed = ImageUpdateRollback {
        target_finality,
        generation,
        deadline_at_ms: deadline_at_ms.ok_or_else(conflict)?,
    };
    Ok((proposed, read_rollback(row, &target, &sandbox)?))
}

// formal: blocked — Read the return only while the target still names its original generation. | BSON decoder | Decided by sandbox_transactions::image_update_recovery_rules::return_with_original. read_rollback judges the return. | image_update_recovery::a_return_needs_its_original_generation
pub fn stored_return(
    reads: ImageUpdateReads,
    ctx: &OperationContext,
    row: &Document,
) -> Result<Option<ImageUpdateRollback>, ApplyError> {
    let target = read_target(reads.immutable_image, row, ctx).map_err(ApplyError::Domain)?;
    let read = || {
        let sandbox = (reads.decode_sandbox)(row).map_err(ApplyError::Domain)?;
        read_rollback(row, &target, &sandbox)
    };
    return_with_original(target.original.provision_generation, read).map_err(
        |refusal| match refusal {
            ReturnRefusal::LostOriginal => corrupt("image rollback lost its original generation"),
            ReturnRefusal::Unread(error) => error,
        },
    )
}
