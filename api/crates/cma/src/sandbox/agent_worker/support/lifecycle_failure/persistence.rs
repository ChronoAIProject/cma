use cma_am_mongo_primitives::guarded::{check_fence, transition_with_fence_where, FenceCheck};
use cma_am_mongo_primitives::transactions::{commit_with, is_transient};
use layer2_core::agent_ownership::execution_authority;
use mongodb::bson::serialize_to_bson;

use super::*;
use crate::store::agent_ownership::FenceError;

impl ScopedTimeout<'_> {
    fn filter(&self, timing: StartupTiming) -> Result<Document, SandboxStoreError> {
        let phase = match timing {
            StartupTiming::Executing | StartupTiming::ExecutionExpired => OpExecPhase::Executing,
            StartupTiming::RollingBack => OpExecPhase::FencingRollback,
        };
        let phase = serialize_to_bson(&phase)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut predicate = self.identity_filter()?;
        predicate.insert("op_lease.phase", phase);
        predicate.extend(timing.clock_filter());
        Ok(predicate)
    }

    fn identity_filter(&self) -> Result<Document, SandboxStoreError> {
        let claim = self.claim;
        let epoch = serialize_to_bson(&claim.receiver_epoch)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "status": "starting",
            "owner": claim.agent.owner.as_str(),
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "$or": crate::store::agent_log_segments::startup_failure::startup_revision_filter(claim)?,
            "op_lease.op_id": &claim.lease.op_id,
            "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": i64::try_from(claim.lease.op_fence)
                .map_err(|_| SandboxStoreError::Corrupt("Invalid startup fence".into()))?,
            "op_lease.owner_member": &claim.lease.owner_member,
            "op_lease.admitted_fence": startup_origin_predicate(&claim.lease)?,
            "op_lease.deadline_at_ms": claim.lease.deadline_at_ms,
            "startup_receiver_epoch": epoch,
        })
    }

    async fn check(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let claim = self.claim;
        if !(self.scope_is_current)()
            || ctx.resource_id() != claim.agent.id.as_str()
            || ctx.lease.op_fence != claim.lease.op_fence
            || ctx.lease.op_id != claim.lease.op_id
            || Some(ctx.owner_epoch) != claim.receiver_epoch
        {
            return Ok(Confirmed::Superseded);
        }
        match check_fence(
            &self.writes.agents,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(write_guard_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let Some(authority) = execution_authority().filter(|authority| {
            authority.is_current()
                && authority.token.agent_id == claim.agent.id
                && authority.token.instance_id == claim.lease.owner_member
                && Some(authority.token.epoch) == claim.receiver_epoch
        }) else {
            return Ok(Confirmed::Superseded);
        };
        match self
            .writes
            .ownership
            .fence_transaction_typed(&authority.token, session)
            .await
        {
            Ok(()) if authority.is_current() => Ok(Confirmed::Applied(())),
            Ok(()) | Err(FenceError::Domain(SandboxStoreError::Conflict)) => {
                Ok(Confirmed::Superseded)
            }
            Err(FenceError::Domain(error)) => Err(error),
            Err(FenceError::Driver(error)) => Err(write_unavailable(error)),
        }
    }

    async fn update(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        predicate: Document,
        mutation: Document,
        witness: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let transition = transition_with_fence_where(
            &self.writes.agents,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
            "starting",
            predicate,
            mutation,
        )
        .await;
        let confirmed = match transition {
            Err(GuardedWriteError::Mongo(error)) if is_transient(&error) => {
                return Err(SandboxStoreError::Conflict);
            }
            result => result.map(Confirmed::from).map_err(write_guard_error)?,
        };
        if confirmed != Confirmed::Applied(()) {
            return Ok(confirmed);
        }
        match commit_with(&mut StartupCommit(session)).await {
            CommitResolution::Committed => Ok(confirmed),
            CommitResolution::Retry(_) => Err(SandboxStoreError::Conflict),
            CommitResolution::Unknown(error) => {
                tracing::debug!(
                    agent_id = ctx.resource_id(),
                    fence = ctx.lease.op_fence,
                    unknown_commit_label =
                        error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT),
                    "Agent startup write needs durable readback"
                );
                self.reconcile_update(ctx, witness).await
            }
            CommitResolution::Failed(error) => Err(write_unavailable(error)),
        }
    }

    pub(super) async fn reconcile_update(
        &self,
        context: &OperationContext,
        witness: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self.writes.begin().await?;
        let result = async {
            match check_fence(
                &self.writes.agents,
                &mut session,
                context.resource_id(),
                context.lease.op_fence,
            )
            .await
            .map_err(write_guard_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let observed = self
                .writes
                .agents
                .find_one(doc! {"$and": [self.identity_filter()?, &witness]})
                .projection(doc! {"startup_open_payload": 1, "startup_open_provenance": 1})
                .session(&mut session)
                .await
                .map_err(write_unavailable)?;
            observed
                .filter(|row| open_fields_match(row, &witness))
                .map(|_| Confirmed::Replayed(()))
                .ok_or_else(unconfirmed_startup_write)
        }
        .await;
        if matches!(&result, Ok(Confirmed::Replayed(()))) {
            return self.confirm_observation(&mut session, ()).await;
        }
        session.abort_guarded().await.map_err(write_unavailable)?;
        result
    }

    async fn confirm_observation<T>(
        &self,
        session: &mut ClientSession,
        value: T,
    ) -> Result<Confirmed<T>, SandboxStoreError> {
        // An observed value confers authority only after the snapshot is
        // committed with majority acknowledgement.
        let commit = commit_with(&mut StartupCommit(session)).await;
        confirm_startup_readback(commit, (self.scope_is_current)(), value)
    }
}

#[async_trait::async_trait]
impl StartupAttemptPersistence for ScopedTimeout<'_> {
    async fn publish_open_notice(
        &self,
        context: &OperationContext,
        notice: layer3_adapter::wire::v4::OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.writes
            .custody
            .publish_open_notice(self.claim, context, notice, self.scope_is_current)
            .await
    }

    fn observe_startup_hold(&self, retry_not_before_ms: i64) {
        let _ = self.startup_hold.set(retry_not_before_ms);
    }

    async fn server_time_ms(&self) -> Result<Option<i64>, SandboxStoreError> {
        self.writes.server_time_ms(self.claim).await
    }

    async fn reserve_purge(
        &self,
        context: &OperationContext,
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
        self.writes
            .custody
            .reserve_startup_purge(self.claim, context, self.scope_is_current)
            .await
    }

    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
        let row = self
            .writes
            .agents
            .find_one(self.filter(StartupTiming::Executing)?)
            .projection(doc! {"startup_open_payload": 1})
            .await
            .map_err(write_unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let originating_fence = self.claim.lease.originating_fence();
        if originating_fence == 0 || originating_fence > self.claim.lease.op_fence {
            return Err(SandboxStoreError::Corrupt(
                "Invalid originating Agent fence".into(),
            ));
        }
        let payload = row
            .get("startup_open_payload")
            .cloned()
            .map(mongodb::bson::deserialize_from_bson)
            .transpose()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(Some(StartupOpenMaterial {
            originating_fence,
            payload,
        }))
    }

    async fn pin_open_payload(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self.writes.begin().await?;
        let checked = self.check(context, &mut session).await?;
        if checked != Confirmed::Applied(()) {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(checked);
        }
        let payload = serialize_to_bson(payload)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let provenance = serialize_to_bson(provenance)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut predicate = self.filter(StartupTiming::Executing)?;
        let Some(row) = self
            .writes
            .agents
            .find_one(predicate.clone())
            .projection(doc! {"startup_open_payload": 1, "startup_open_provenance": 1})
            .session(&mut session)
            .await
            .map_err(write_unavailable)?
        else {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(Confirmed::Superseded);
        };
        match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) => {}
            (Some(existing_payload), Some(existing_provenance))
                if existing_payload == &payload && existing_provenance == &provenance =>
            {
                return self.confirm_observation(&mut session, ()).await;
            }
            (Some(_), Some(existing_provenance)) if existing_provenance == &provenance => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                return Err(SandboxStoreError::Conflict);
            }
            _ => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                return Err(SandboxStoreError::Corrupt(
                    "Agent startup Open pin has missing or conflicting provenance".into(),
                ));
            }
        }
        predicate.insert("startup_open_payload", doc! {"$exists": false});
        predicate.insert("startup_open_provenance", doc! {"$exists": false});
        self.update(
            context,
            &mut session,
            predicate,
            doc! {"$set": {"startup_open_payload": &payload, "startup_open_provenance": &provenance}},
            doc! {"op_lease.phase": "executing", "startup_open_payload": payload,
                "startup_open_provenance": provenance},
        )
        .await
    }

    async fn confirmed_rollback_lease(
        &self,
        context: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let mut session = self.writes.begin().await?;
        if self.check(context, &mut session).await? != Confirmed::Applied(()) {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(None);
        }
        let Some(row) = self
            .writes
            .agents
            .find_one(self.filter(StartupTiming::RollingBack)?)
            .projection(doc! {"op_lease": 1})
            .session(&mut session)
            .await
            .map_err(write_unavailable)?
        else {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(None);
        };
        let lease = row
            .get_document("op_lease")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let lease = mongodb::bson::deserialize_from_document(lease.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        match self.confirm_observation(&mut session, lease).await? {
            Confirmed::Applied(lease) | Confirmed::Replayed(lease) => Ok(Some(lease)),
            Confirmed::StaleFence | Confirmed::Superseded => Ok(None),
        }
    }

    async fn publish_failed(
        &self,
        context: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !proof.matches(context) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent rollback proof changed before publication",
            ));
        }
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        self.writes
            .custody
            .publish_failed_startup(self.claim, context, &proof, cause, self.scope_is_current)
            .await
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for ScopedTimeout<'_> {
    async fn mark_fencing_rollback(
        &self,
        context: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let mut session = self.writes.begin().await?;
        match self.check(context, &mut session).await? {
            Confirmed::StaleFence => return Ok(Confirmed::StaleFence),
            Confirmed::Superseded => return Ok(Confirmed::Superseded),
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
        }
        let agents = &self.writes.agents;
        if let Some(row) = agents
            .find_one(self.filter(StartupTiming::RollingBack)?)
            .session(&mut session)
            .await
            .map_err(write_unavailable)?
        {
            let previous = row.get("op_rollback_cause").cloned().ok_or_else(|| {
                SandboxStoreError::Corrupt("Agent rollback cause is absent".into())
            })?;
            let previous = mongodb::bson::deserialize_from_bson(previous)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            return self.confirm_observation(&mut session, previous).await;
        }
        let Some(cause) = cause else {
            return Ok(Confirmed::Superseded);
        };
        let timing = match cause {
            RollbackCause::Deadline => StartupTiming::ExecutionExpired,
            RollbackCause::EffectRefused => StartupTiming::Executing,
        };
        let encoded = serialize_to_bson(&cause)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let outcome = self
            .update(
                context,
                &mut session,
                self.filter(timing)?,
                doc! {"$set": {
                    "op_lease.phase": "fencing_rollback",
                    "op_rollback_cause": &encoded,
                }},
                doc! {"op_lease.phase": "fencing_rollback", "op_rollback_cause": encoded},
            )
            .await?;
        Ok(match outcome {
            Confirmed::Applied(()) => Confirmed::Applied(cause),
            Confirmed::Replayed(()) => Confirmed::Replayed(cause),
            Confirmed::StaleFence => Confirmed::StaleFence,
            Confirmed::Superseded => Confirmed::Superseded,
        })
    }

    async fn schedule_retry(
        &self,
        context: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        if let Some(retry_not_before_ms) = self.startup_hold.get() {
            return self
                .writes
                .custody
                .schedule_startup_hold(
                    self.claim,
                    context,
                    *retry_not_before_ms,
                    self.scope_is_current,
                )
                .await;
        }
        if ready_at_ms > context.lease.deadline_at_ms {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent retry exceeds deadline",
            ));
        }
        let mut session = self.writes.begin().await?;
        let checked = self.check(context, &mut session).await?;
        if checked != Confirmed::Applied(()) {
            return Ok(checked);
        }
        let mut filter = self.filter(StartupTiming::Executing)?;
        filter.insert("record.work.attempts", i64::from(context.attempt));
        let ready_at = mongodb::bson::DateTime::from_millis(ready_at_ms)
            .try_to_rfc3339_string()
            .map_err(|_| SandboxStoreError::InvalidTransaction("Invalid Agent retry date"))?;
        // The effect attempt has ended. Let the next claim advance the fence
        // at the persisted retry time without extending the incumbent lease.
        self.update(
            context,
            &mut session,
            filter,
            doc! {
                "$set": {"work_ready_at": &ready_at, "record.work.ready_at": &ready_at},
                "$min": {"op_lease.lease_until_ms": ready_at_ms},
                "$inc": {"record.work.attempts": 1_i64},
            },
            doc! {
                "op_lease.phase": "executing",
                "op_lease.lease_until_ms": {"$lte": ready_at_ms},
                "work_ready_at": &ready_at,
                "record.work.ready_at": &ready_at,
                "record.work.attempts": i64::from(context.attempt) + 1,
            },
        )
        .await
    }
}
