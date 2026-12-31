use super::{
    conflict, corrupt, guarded, read_target, ApplyError, ImageUpdateRollback, ImageUpdateRows,
    ImageUpdateTargetFinality,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, QuiescenceProof};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_core_store::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence_where, FenceCheck,
    TransitionOutcome,
};
use cma_core_store::sandbox_transactions::image_update_permits::read_rollback;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};

use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

pub(in crate::store) fn recovery_quiescence_filter(
    ctx: &OperationContext,
    current: &Sandbox,
    revision: Document,
) -> Result<Document, SandboxStoreError> {
    if current.id != ctx.sandbox_id
        || ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
        || ctx.lease.phase != OpExecPhase::Executing
        || current
            .in_flight_operation()
            .is_none_or(|lease| lease.originating_fence() != ctx.lease.originating_fence())
    {
        return Err(SandboxStoreError::Conflict);
    }
    let authority = sandbox_phase_filter("rotating", ctx, OpExecPhase::Executing, true)?;
    lifecycle_admission_filter(
        current.id.as_str(),
        Some(ctx.lease.op_fence),
        "rotating",
        doc! { "$and": [
            revision,
            authority,
            { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } },
        ] },
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl MongoSandboxStore {
    /// Admit pre-launch provider work for an unpublished native source. Provider
    /// effects still require current custody and their own fresh evidence.
    pub(crate) async fn admits_unpublished_image_update_provider(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;

        let QuiescenceTarget::Allocation {
            allocation_id,
            claim: Some(claim),
            controller: None,
        } = &ctx.quiescence_target
        else {
            return Ok(false);
        };
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || allocation_id != ctx.sandbox_id.as_str()
        {
            return Ok(false);
        }
        let Some((sandbox, target, _)) = self
            .core()
            .read_image_update_unlaunched_source(&ImageUpdateRows, ctx)
            .await?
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
        Ok(state.validate_for(&sandbox).is_ok()
            && state.operation_id == ctx.lease.op_id
            && sandbox.runtime.is_none()
            && sandbox.lifecycle.suspended_runtime.as_deref() == Some(&target.original)
            && !claim.uid.is_empty()
            && !claim.resource_version.is_empty()
            && stored.uid == claim.uid
            && stored.resource_version == claim.resource_version
            && stored.uid == authority.claim.uid
            && stored.request == authority.claim.request
            && stored.name == authority.claim.name
            && stored.sandbox_name == authority.claim.sandbox_name
            && attachment
                .identity()
                .is_ok_and(|id| id == state.proof.home_identity))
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
    async fn stage_anchored_image_rollback(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        target_finality: ImageUpdateTargetFinality,
        now_ms: i64,
    ) -> Result<Confirmed<ImageUpdateRollback>, ApplyError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || !proof.matches(ctx)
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
        let target = read_target(&ImageUpdateRows, &row, ctx).map_err(ApplyError::Domain)?;
        let generation = target.generation.checked_add(1).ok_or_else(conflict)?;
        let sandbox = super::read_sandbox(&row).map_err(ApplyError::Domain)?;
        let source = target.original_provider_generation(&sandbox)?;
        if !target_finality.ends(&row, &target, source)? {
            return Err(conflict());
        }
        let proposed = ImageUpdateRollback {
            target_finality,
            generation,
            deadline_at_ms: anchor_rollback_deadline_ms(now_ms, ctx.lease.deadline_at_ms)
                .ok_or_else(conflict)?,
        };
        if let Some(stored) = read_rollback(&row, &target, &sandbox)? {
            return if stored.target_finality == proposed.target_finality {
                Ok(Confirmed::Replayed(stored))
            } else {
                Err(conflict())
            };
        }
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
        match result {
            Ok(Confirmed::Applied(leg)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(leg)),
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error) => Err(unavailable(error)),
            },
            other => {
                session.abort_guarded().await.map_err(unavailable)?;
                other.map_err(domain)
            }
        }
    }

    pub(crate) async fn read_anchored_image_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateRollback>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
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
        let target = read_target(&ImageUpdateRows, &row, ctx)?;
        if target.original.provision_generation.is_none() {
            return Err(domain(corrupt(
                "image rollback lost its original generation".into(),
            )));
        }
        let sandbox = super::read_sandbox(&row)?;
        read_rollback(&row, &target, &sandbox).map_err(domain)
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

const ANCHOR_ROLLBACK_MAX_WINDOW_MS: i64 = 60_000;
const ANCHOR_ROLLBACK_CLEANUP_RESERVE_MS: i64 = 15_000;

/// Bound the anchored original-image relaunch leg by both 60 s and the
/// remaining end-to-end 120 s update budget, reserving time for verified
/// suspension and Paused publication if the anchor itself cannot start.
pub(crate) fn anchor_rollback_deadline_ms(now_ms: i64, lease_deadline_at_ms: i64) -> Option<i64> {
    if now_ms <= 0 || lease_deadline_at_ms <= 0 {
        return None;
    }
    let per_leg = now_ms.checked_add(ANCHOR_ROLLBACK_MAX_WINDOW_MS)?;
    let budget_cap = lease_deadline_at_ms
        .saturating_sub(ANCHOR_ROLLBACK_CLEANUP_RESERVE_MS)
        .max(1);
    Some(per_leg.min(budget_cap))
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
