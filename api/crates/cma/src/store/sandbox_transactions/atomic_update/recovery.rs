use super::{
    conflict, corrupt, guarded, permits, read_target, ApplyError, ImageUpdateRollback,
    ImageUpdateTargetFinality,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, QuiescenceProof};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence_where, FenceCheck,
    TransitionOutcome,
};
use cma_core_store::retained_provider_readback::settlement_rules::{
    settled_commit, staged_write, SettledCommit, StagedWrite,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_deadline_ms, image_anchor_read, image_anchor_replay, image_leg, image_recovery_claim,
    image_recovery_fence, image_recovery_guard, image_recovery_source, reserve_anchor, ImageAnchorRead, ImageAnchorStep,
    ImageLeg, ImageRecoveryClaim, ImageRecoveryRead, ImageRecoverySource, ImageRecoveryStep,
    ReserveAnchor,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};

use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

// formal: blocked — Qualify the claimed execution before building its guarded quiescence write. | BSON and Sandbox projection | Pass the current parent and originating fence to image_recovery_fence, then use image_recovery_guard for the actual fence, phase and deadline with the exact attempt predicate. | store::sandbox_transactions::atomic_update::late_target_tests::recovery_quiescence_rejects_a_delayed_attempt_with_unchanged_lease_and_revision
pub(in crate::store) fn recovery_quiescence_filter(
    ctx: &OperationContext,
    current: &Sandbox,
    revision: Document,
) -> Result<Document, SandboxStoreError> {
    let qualified = image_recovery_fence(
        ctx.lease.op_kind,
        ctx.lease.phase,
        ctx.sandbox_id.as_str(),
        current.id.as_str(),
        ctx.lease.originating_fence(),
        current
            .in_flight_operation()
            .map(|lease| lease.originating_fence()),
    );
    let guard = image_recovery_guard(qualified, current.id.as_str(), ctx.lease.op_fence)
        .ok_or(SandboxStoreError::Conflict)?;
    let authority = sandbox_phase_filter(guard.status, ctx, guard.phase, true)?;
    lifecycle_admission_filter(
        guard.sandbox,
        Some(guard.fence),
        guard.status,
        doc! { "$and": [
            revision,
            authority,
            { "$expr": { (guard.comparison): [{ "$toLong": guard.clock }, guard.deadline] } },
        ] },
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl MongoSandboxStore {
    /// Admit pre-launch provider work for an unpublished native source. Provider
    /// effects still require current custody and their own fresh evidence.
    // formal: blocked — Match unpublished recovery to the original allocation and kept Home. | Majority read and native claim projection | Borrow the actual allocation through image_recovery_claim, then pass its UID and version, stored claim and receipt to image_recovery_source before reading Home identity. | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::no_agent_crashloop_recovery_keeps_original_home_pending_workspace_and_reserved_floor
    pub(crate) async fn admits_unpublished_image_update_provider(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let Some(claim) = image_recovery_claim(
            ctx.lease.op_kind,
            ctx.sandbox_id.as_str(),
            ctx.receiver_claim().target,
        ) else {
            return Ok(false);
        };
        let Some((sandbox, target, _)) = self.read_image_update_unlaunched_source(ctx).await?
        else {
            return Ok(false);
        };
        let Some(state) = &sandbox.lifecycle.unpublished_recovery else {
            return Ok(false);
        };
        let Some(home) = &sandbox.lifecycle.home else {
            return Ok(false);
        };
        let Some(attachment) = home.attachment() else {
            return Ok(false);
        };
        let Some((stored, authority)) = home
            .retained_native_claim()
            .zip(attachment.receipt.native_authority.as_ref())
        else {
            return Ok(false);
        };
        let source = ImageRecoverySource {
            operation: &state.operation_id,
            validated: state.validate_for(&sandbox).is_ok(),
            running: sandbox.runtime.is_some(),
            original: sandbox.lifecycle.suspended_runtime.as_deref() == Some(&target.original),
            retained: ImageRecoveryClaim {
                uid: &stored.uid,
                name: &stored.name,
                sandbox_name: stored.sandbox_name.as_deref(),
            },
            version: &stored.resource_version,
            receipt: ImageRecoveryClaim {
                uid: &authority.claim.uid,
                name: &authority.claim.name,
                sandbox_name: authority.claim.sandbox_name.as_deref(),
            },
            same_request: stored.request == authority.claim.request,
            home: &state.proof.home_identity,
        };
        let observe = |read| image_recovery_source(&ctx.lease.op_id, claim, source, read);
        if !matches!(
            observe(ImageRecoveryRead::Pending),
            ImageRecoveryStep::ReadHome
        ) {
            return Ok(false);
        }
        let identity = attachment.identity().ok();
        Ok(matches!(
            observe(ImageRecoveryRead::Observed(identity.as_deref())),
            ImageRecoveryStep::Admit
        ))
    }

    /// The receipt is bound to the context captured before provider I/O.
    pub(crate) async fn commit_runtime_recovery_quiescence(
        &self,
        ctx: &OperationContext,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        crate::store::lifecycle_transaction::commit_lifecycle_with_recovery(
            self,
            mutation,
            None,
            Some(ctx),
        )
        .await
    }

    /// Reserve the original-image boot once under R1.
    // formal: blocked — Stage and preserve one anchored rollback reservation. | BSON and MongoDB transaction | Use image_leg, image_finality, closed_target, anchor_deadline_ms, image_anchor_replay and reserve_anchor in original read order. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_takeover_replays_the_anchor_without_replacing_the_original_pin
    async fn stage_anchored_image_rollback(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        target_finality: ImageUpdateTargetFinality,
        now_ms: i64,
    ) -> Result<Confirmed<ImageUpdateRollback>, ApplyError> {
        if !matches!(
            image_leg(ctx.lease.op_kind, ctx.lease.phase),
            Some(ImageLeg::Anchor)
        ) || !proof.matches(ctx)
        {
            return Err(conflict());
        }
        match check_fence(
            &self.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guarded)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let predicate = sandbox_phase_filter("rotating", ctx, OpExecPhase::FencingRollback, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
        let generation =
            cma_operation_runner::writer::next_revision(target.generation).ok_or_else(conflict)?;
        let sandbox = super::read_sandbox(&row).map_err(ApplyError::Domain)?;
        if !target_finality.matches(&target, target.original_provider_generation(&sandbox)?)
            || !permits::closed_target_launch_matches(&row, &target_finality.closed_launch)?
        {
            return Err(conflict());
        }
        let proposed = ImageUpdateRollback {
            target_finality,
            generation,
            deadline_at_ms: anchor_rollback_deadline_ms(now_ms, ctx.lease.deadline_at_ms)
                .ok_or_else(conflict)?,
        };
        let stored = permits::read_rollback(&row, &target, &sandbox)?.map(|leg| {
            let same_finality = image_anchor_replay(leg.observation(), proposed.observation());
            (leg, same_finality)
        });
        let proposed = match reserve_anchor(stored, proposed) {
            ReserveAnchor::Insert(leg) => leg,
            ReserveAnchor::Replay(leg) => return Ok(Confirmed::Replayed(leg)),
            ReserveAnchor::Refuse => return Err(conflict()),
        };
        let result = transition_with_fence_where(
            &self.sandboxes, session, ctx.resource_id(), ctx.lease.op_fence, "rotating",
            doc! { "$and": [predicate, doc! { "op_image_update_rollback": { "$exists": false } }] },
            doc! { "$set": { "op_image_update_rollback": bson::serialize_to_document(&proposed).map_err(|error| corrupt(error.to_string()))? } },
        ).await.map_err(guarded)?;
        match result {
            TransitionOutcome::Applied => Ok(Confirmed::Applied(proposed)),
            TransitionOutcome::StaleFence => Ok(Confirmed::StaleFence),
            TransitionOutcome::Superseded => Ok(Confirmed::Superseded),
        }
    }

    /// An uncertain or rejected reservation cannot authorize a provider call.
    /// A retry reads the same generation and absolute deadline from Mongo.
    pub(crate) async fn reserve_anchored_image_rollback(
        &self,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        target_finality: ImageUpdateTargetFinality,
    ) -> Result<Confirmed<ImageUpdateRollback>, SandboxStoreError> {
        let now = self.sandbox_phases("rotating").server_time_ms().await?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .stage_anchored_image_rollback(&mut session, ctx, proof, target_finality, now)
            .await;
        match staged_write(result) {
            StagedWrite::Commit(leg) => {
                match settled_commit(commit_transaction(&mut session).await) {
                    SettledCommit::Applied => Ok(Confirmed::Applied(leg)),
                    SettledCommit::ReadBack(error) | SettledCommit::Unavailable(error) => {
                        Err(unavailable(error))
                    }
                }
            }
            StagedWrite::Abort(other) => {
                session.abort_guarded().await.map_err(unavailable)?;
                other.map_err(domain)
            }
        }
    }

    // formal: blocked — Read the Anchor reservation and validate the original generation. | Majority read and BSON | Select the admitted leg with image_leg and pass the stored original generation to image_anchor_read before decoding the Sandbox. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_takeover_replays_the_anchor_without_replacing_the_original_pin
    pub(crate) async fn read_anchored_image_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateRollback>, SandboxStoreError> {
        let leg = image_leg(ctx.lease.op_kind, ctx.lease.phase);
        if matches!(
            image_anchor_read(&leg, ImageAnchorRead::Scope),
            ImageAnchorStep::Conflict
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let predicate = sandbox_phase_filter("rotating", ctx, OpExecPhase::FencingRollback, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let target = read_target(&row, ctx)?;
        if matches!(
            image_anchor_read(
                &leg,
                ImageAnchorRead::Original(target.original.provision_generation)
            ),
            ImageAnchorStep::Corrupt
        ) {
            return Err(domain(corrupt(
                "image rollback lost its original generation".into(),
            )));
        }
        let sandbox = super::read_sandbox(&row)?;
        super::permits::read_rollback(&row, &target, &sandbox).map_err(domain)
    }
}

fn domain(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Bound the anchored original-image relaunch leg by both 60 s and the
/// remaining end-to-end 120 s update budget, reserving time for verified
/// suspension and Paused publication if the anchor itself cannot start.
pub(crate) fn anchor_rollback_deadline_ms(now_ms: i64, lease_deadline_at_ms: i64) -> Option<i64> {
    anchor_deadline_ms(now_ms, lease_deadline_at_ms)
}

#[cfg(test)]
mod anchor_budget_tests {
    use super::anchor_rollback_deadline_ms;

    #[test]
    fn bounds_anchor_leg_by_both_sixty_seconds_and_remaining_update_budget() {
        let admitted_at = 1_000_000;
        let lease_deadline = admitted_at + 120_000;
        // Prompt target exit at +10 s gets the full 60 s anchor window (within 105 s cap).
        assert_eq!(
            anchor_rollback_deadline_ms(admitted_at + 10_000, lease_deadline),
            Some(admitted_at + 70_000)
        );
        // Late refusal at +80 s is capped to lease_deadline - 15 s (25 s anchor + 15 s cleanup).
        assert_eq!(
            anchor_rollback_deadline_ms(admitted_at + 80_000, lease_deadline),
            Some(admitted_at + 105_000)
        );
        // Very late refusal past the reserve leaves no positive remaining anchor window (> 0).
        let expired = anchor_rollback_deadline_ms(admitted_at + 115_000, lease_deadline).unwrap();
        assert!(expired > 0 && expired <= admitted_at + 115_000);
        // Non-positive timestamps are rejected.
        assert_eq!(anchor_rollback_deadline_ms(0, lease_deadline), None);
        assert_eq!(anchor_rollback_deadline_ms(admitted_at, 0), None);
    }
}
