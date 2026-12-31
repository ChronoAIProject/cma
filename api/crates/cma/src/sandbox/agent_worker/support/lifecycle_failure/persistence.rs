use cma_am_mongo_primitives::guarded::{check_fence, transition_with_fence_where, FenceCheck};
use cma_am_mongo_primitives::transactions::commit_with;
use cma_operation_runner::fenced_timeout::{
    startup_confirm_rollback_cause, startup_fence_allows_effect, startup_lease_phase,
    startup_open_origin, startup_read_completion, startup_retained_rollback,
    startup_retry_admission, startup_retry_attempt, startup_retry_within_deadline, startup_rollback_admission,
    startup_rollback_custody_refusal,
    startup_rollback_failure_evidence, startup_rollback_lease_in_scope, startup_snapshot_action,
    startup_write_completion, startup_write_witness, StartupOpenOrigin, StartupReadCompletion,
    StartupRetryAdmission, StartupRollbackAdmission, StartupRollbackFailureEvidence, StartupSnapshotAction,
    StartupWriteCompletion,
};
use mongodb::bson::serialize_to_bson;

use super::*;
use crate::store::agent_worker_transaction::startup_transaction;

impl ScopedTimeout<'_> {
    pub(super) fn filter(&self, timing: StartupTiming) -> Result<Document, SandboxStoreError> {
        let phase = startup_lease_phase(timing);
        let phase = serialize_to_bson(&phase)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut predicate = self.identity_filter()?;
        predicate.insert("op_lease.phase", phase);
        predicate.extend(startup_clock_filter(timing));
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
                .projection(open_pin::fields())
                .session(&mut session)
                .await
                .map_err(write_unavailable)?;
            observed
                .filter(|row| open_fields_match(row, &witness))
                .map(|_| Confirmed::Replayed(()))
                .ok_or_else(unconfirmed_startup_write)
        }
        .await;
        match startup_snapshot_action(result) {
            StartupSnapshotAction::ConfirmReplay => self.confirm_observation(&mut session, ()).await,
            StartupSnapshotAction::Abort(observation) => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                observation
            }
        }
    }

    pub(super) async fn confirm_observation<T>(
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

    fn observe_startup_skill_failure(&self, failure: StartupSkillFailure) {
        let _ = self.startup_skill_failure.set(failure);
    }

    fn observe_worktree_refusal(&self, refusal: StartupWorktreeRefusal) {
        let _ = self.worktree_refusal.set(refusal);
    }

    async fn read_worktree_refusal(
        &self,
        context: &OperationContext,
    ) -> Result<Option<StartupWorktreeRefusal>, SandboxStoreError> {
        let mut filter = self.filter(StartupTiming::RollingBack)?;
        filter.insert(WORKTREE_REFUSAL, doc! {"$exists": true});
        let row = self
            .writes
            .agents
            .find_one(filter)
            .projection(doc! {(WORKTREE_REFUSAL): 1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(write_unavailable)?;
        let refusal = row
            .and_then(|mut row| row.remove(WORKTREE_REFUSAL))
            .map(mongodb::bson::deserialize_from_bson::<StartupWorktreeRefusal>)
            .transpose()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if refusal
            .as_ref()
            .is_some_and(|refusal| !refusal.matches(context))
        {
            return Err(SandboxStoreError::Corrupt(
                "Agent checkout refusal has the wrong Open identity".into(),
            ));
        }
        Ok(refusal)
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

    // formal: core — Qualify the actual lease through startup_open_origin before cloning the pinned payload. | fenced_timeout::driver::startup_open_origin
    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
        match startup_open_origin(&self.claim.lease.observe()) {
            StartupOpenOrigin::NotExecuting => Ok(None),
            StartupOpenOrigin::Corrupt => Err(SandboxStoreError::Corrupt(
                "Invalid originating Agent fence".into(),
            )),
            StartupOpenOrigin::Use(originating_fence) => Ok(Some(StartupOpenMaterial {
                originating_fence,
                payload: self.claim.startup_open_payload.clone(),
            })),
        }
    }

    async fn pin_open_payload(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        resolved_skills: Option<&[ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.pin_open(context, payload, provenance, resolved_skills)
            .await
    }

    // formal: blocked — Decode the guarded Store snapshot, then apply startup_read_completion and startup_rollback_lease_in_scope at the original scope samples. | fenced_timeout::driver::startup_rollback_lease_requires_settlement_and_current_scope
    async fn confirmed_rollback_lease(
        &self,
        context: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_rollback_lease",
            startup_transaction::cutoff(None),
            &(self, context),
            |&(persistence, context), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    let checked = persistence.check_typed(context, session).await?;
                    if !startup_fence_allows_effect(checked) {
                        return Ok((None, false));
                    }
                    let Some(row) = persistence
                        .writes
                        .agents
                        .find_one(persistence.filter(StartupTiming::RollingBack)?)
                        .projection(doc! {"op_lease": 1})
                        .session(&mut *session)
                        .await?
                    else {
                        return Ok((None, false));
                    };
                    let lease = row
                        .get_document("op_lease")
                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    let lease: ActiveOpLease =
                        mongodb::bson::deserialize_from_document(lease.clone())
                            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    let lease = startup_rollback_lease_in_scope(lease, (persistence.scope_is_current)());
                    let commit = lease.is_some();
                    Ok((lease, commit))
                })
            },
        )
        .await?;
        match startup_read_completion(attempt) {
            StartupReadCompletion::Settled(lease) => Ok(lease.and_then(|lease| {
                startup_rollback_lease_in_scope(lease, (self.scope_is_current)())
            })),
            StartupReadCompletion::Deadline => Err(startup_transaction::deadline_error()),
            StartupReadCompletion::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
        }
    }

    async fn publish_failed(
        &self,
        context: &OperationContext,
        proof: StartupRollbackProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::RollbackConfirmation as _;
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
    type Error = SandboxStoreError;

    // Each guarded transaction separately checks scope, owner, live fence and phase.
    // formal: no decision — Return the exact supplied candidate context.
    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(Some(context.clone()))
    }

    // formal: blocked — Apply startup_rollback_custody_refusal, startup_retained_rollback and startup_rollback_admission around the guarded Store read, write and scope samples. | fenced_timeout::driver::startup_retained_rollback_preserves_scope_and_custody
    async fn mark_fencing_rollback(
        &self,
        context: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_fencing_rollback",
            startup_transaction::cutoff(None),
            &(self, context, cause),
            |&(persistence, context, cause), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    let checked = persistence.check_typed(context, session).await?;
                    if let Some(refusal) = startup_rollback_custody_refusal(checked) {
                        return Ok(((refusal, None), false));
                    }
                    if let Some(row) = persistence
                        .writes
                        .agents
                        .find_one(persistence.filter(StartupTiming::RollingBack)?)
                        .session(&mut *session)
                        .await?
                    {
                        let previous = row.get("op_rollback_cause").cloned().ok_or_else(|| {
                            SandboxStoreError::Corrupt("Agent rollback cause is absent".into())
                        })?;
                        let previous: RollbackCause =
                            mongodb::bson::deserialize_from_bson(previous)
                                .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                        let (outcome, commit) =
                            startup_retained_rollback(previous, (persistence.scope_is_current)());
                        return Ok(((outcome, None), commit));
                    }
                    let (cause, timing, retain_failure_evidence) = match startup_rollback_admission(cause) {
                        StartupRollbackAdmission::Superseded => {
                            return Ok(((Confirmed::Superseded, None), false));
                        }
                        StartupRollbackAdmission::Conflict => {
                            return Err(SandboxStoreError::Conflict.into())
                        }
                        StartupRollbackAdmission::Write { cause, timing, retain_failure_evidence } => {
                            (cause, timing, retain_failure_evidence)
                        }
                    };
                    let encoded = serialize_to_bson(&cause)
                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    let mut marker =
                        doc! {"op_lease.phase": "fencing_rollback", "op_rollback_cause": encoded};
                    if retain_failure_evidence {
                        let worktree = persistence.worktree_refusal.get();
                        let skill = if worktree.is_none() {
                            persistence.startup_skill_failure.get()
                        } else {
                            None
                        };
                        match startup_rollback_failure_evidence(worktree, skill) {
                            StartupRollbackFailureEvidence::Worktree(refusal) => {
                                marker.insert(
                                    WORKTREE_REFUSAL,
                                    serialize_to_bson(refusal)
                                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?,
                                );
                            }
                            StartupRollbackFailureEvidence::Skill(failure) => {
                                marker.insert(
                                    SKILL_FAILURE,
                                    serialize_to_bson(failure)
                                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?,
                                );
                            }
                            StartupRollbackFailureEvidence::None => {}
                        }
                    }
                    if !(persistence.scope_is_current)() {
                        return Ok(((Confirmed::Superseded, None), false));
                    }
                    let transition = transition_with_fence_where(
                        &persistence.writes.agents,
                        session,
                        context.resource_id(),
                        context.lease.op_fence,
                        "starting",
                        persistence.filter(timing)?,
                        doc! {"$set": &marker},
                    )
                    .await?;
                    let ((confirmed, witness), commit) =
                        startup_write_witness(confirmed_transition(transition), (cause, marker));
                    Ok(((startup_confirm_rollback_cause(confirmed, cause), witness), commit))
                })
            },
        )
        .await?;
        match startup_write_completion(attempt) {
            StartupWriteCompletion::Confirmed(confirmed) => Ok(confirmed),
            StartupWriteCompletion::Deadline => Err(startup_transaction::deadline_error()),
            StartupWriteCompletion::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
            StartupWriteCompletion::Readback((cause, marker)) => {
                let confirmed = self.reconcile_update(context, marker).await?;
                Ok(startup_confirm_rollback_cause(confirmed, cause))
            }
        }
    }

    // formal: blocked — Apply startup_retry_admission and startup_retry_attempt before the guarded Store write, then startup_write_completion to its result. | fenced_timeout::driver::startup_hold_takes_priority_over_the_ordinary_retry_deadline
    async fn schedule_retry(
        &self,
        context: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let ready_at_ms = match startup_retry_admission(
            self.startup_hold.get().copied(), ready_at_ms,
        ) {
            StartupRetryAdmission::Hold(retry_not_before_ms) => {
                return self.writes.custody.schedule_startup_hold(
                    self.claim, context, retry_not_before_ms, self.scope_is_current,
                ).await;
            }
            StartupRetryAdmission::Schedule(ready_at_ms) => ready_at_ms,
        };
        if !startup_retry_within_deadline(ready_at_ms, context.lease.deadline_at_ms) {
            return Err(SandboxStoreError::InvalidTransaction("Agent retry exceeds deadline"));
        }
        let ready_at = mongodb::bson::DateTime::from_millis(ready_at_ms)
            .try_to_rfc3339_string()
            .map_err(|_| SandboxStoreError::InvalidTransaction("Invalid Agent retry date"))?;
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_schedule_retry",
            startup_transaction::cutoff(Some(context.lease.deadline_at_ms)),
            &(self, context, ready_at_ms, &ready_at),
            |&(persistence, context, ready_at_ms, ready_at), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    let checked = persistence.check_typed(context, session).await?;
                    if !startup_fence_allows_effect(checked) {
                        return Ok(((checked, None), false));
                    }
                    let mut filter = persistence.filter(StartupTiming::Executing)?;
                    let attempt = startup_retry_attempt(context.attempt);
                    filter.insert("record.work.attempts", attempt.current);
                    if !(persistence.scope_is_current)() {
                        return Ok(((Confirmed::Superseded, None), false));
                    }
                    // The effect attempt has ended. Let the next claim advance the fence
                    // at the persisted retry time without extending the incumbent lease.
                    let transition = transition_with_fence_where(
                        &persistence.writes.agents,
                        session,
                        context.resource_id(),
                        context.lease.op_fence,
                        "starting",
                        filter,
                        doc! {
                            "$set": {"work_ready_at": ready_at, "record.work.ready_at": ready_at},
                            "$min": {"op_lease.lease_until_ms": ready_at_ms},
                            "$inc": {"record.work.attempts": attempt.increment},
                        },
                    )
                    .await?;
                    let confirmed = confirmed_transition(transition);
                    let commit = startup_fence_allows_effect(confirmed);
                    let witness = commit.then(|| {
                        doc! {
                            "op_lease.phase": "executing",
                            "op_lease.lease_until_ms": {"$lte": ready_at_ms},
                            "work_ready_at": ready_at,
                            "record.work.ready_at": ready_at,
                            "record.work.attempts": attempt.next,
                        }
                    });
                    Ok(((confirmed, witness), commit))
                })
            },
        )
        .await?;
        match startup_write_completion(attempt) {
            StartupWriteCompletion::Confirmed(confirmed) => Ok(confirmed),
            StartupWriteCompletion::Deadline => Err(startup_transaction::deadline_error()),
            StartupWriteCompletion::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
            StartupWriteCompletion::Readback(witness) => {
                self.reconcile_update(context, witness).await
            }
        }
    }
}
