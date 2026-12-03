use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::released_runtime::ReleasedLane;

impl MongoSandboxStore {
    /// Publish a provider observation while retaining the original create lease.
    pub(crate) async fn save_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.write_cold_create_progress(ctx, expected_revision, next, None)
            .await
    }

    /// Bind the initial Home to the observed release in the same transaction
    /// as the numbered Create write.
    pub(crate) async fn save_cold_create_progress_against_release(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        release: &layer3_adapter::ReleasedRuntime,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.write_cold_create_progress(ctx, expected_revision, next, Some(release))
            .await
    }

    async fn write_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        release: Option<&layer3_adapter::ReleasedRuntime>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let markers = cold_allocation_dispatch_forms(ctx)?;
        if ctx.lease.phase != OpExecPhase::Executing
            || next.id != ctx.sandbox_id
            || next.status != SandboxStatus::Provisioning
            || expected_revision.checked_add(1) != Some(next.revision)
            || next.runtime.as_ref().is_some_and(|binding| {
                binding.provision_generation != Some(ctx.runtime_generation)
                    || !binding.valid_boot_id()
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid cold create progress",
            ));
        }
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let revision =
            signed(expected_revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let mut predicates = vec![
            authority,
            doc! {"$expr": {"$and": [
                {"$eq": ["$revision", revision]},
                {"$eq": ["$owner", {"$literal": next.owner.as_str()}]},
                {"$in": ["$op_create_allocation_dispatch", {"$literal": markers}]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
            ]}},
        ];
        if release.is_some() {
            predicates.push(doc! {"$expr": {"$in": [
                {"$type": "$record.lifecycle.home"}, ["missing", "null"],
            ]}});
        }
        let predicate = doc! {"$and": predicates};
        let fields = crate::store::sandboxes::sandbox_replacement_fields(next)?;
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let transactional_release = release.filter(|_| self.released_lanes.is_some());
        if let Some(release) = transactional_release {
            start_transaction(&mut session).await.map_err(unavailable)?;
            if let Err(error) = self
                .fence_released_admission(release, ReleasedLane::Agent, &mut session)
                .await
            {
                session.abort_guarded().await.map_err(unavailable)?;
                return Err(error);
            }
        }
        let outcome = transition_with_fence_where(
            &self.sandboxes,
            &mut session,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            predicate,
            doc! {"$set": fields},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => unavailable(error),
            GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
        });
        if transactional_release.is_none() {
            return outcome;
        }
        if !matches!(outcome, Ok(TransitionOutcome::Applied)) {
            session.abort_guarded().await.map_err(unavailable)?;
            return outcome;
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => outcome,
            _ => Err(SandboxStoreError::Unavailable(
                "Create Home reservation commit unresolved".into(),
            )),
        }
    }
}
