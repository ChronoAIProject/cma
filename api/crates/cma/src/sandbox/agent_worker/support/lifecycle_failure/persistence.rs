use cma_am_mongo_primitives::guarded::{check_fence, transition_with_fence_where, FenceCheck};
use cma_am_mongo_primitives::transactions::commit_with;
use cma_operation_runner::fenced_timeout::start_agent_rules::{
    startup_open_lease, startup_retry_action, startup_rollback_evidence, startup_rollback_marker,
    startup_write, startup_write_settlement, StartupOpenLease, StartupRetryAction,
    StartupRollbackClock, StartupRollbackEvidence, StartupRollbackMarker, StartupWrite,
    StartupWriteSettlement, StoredStartupRollback,
};
use cma_operation_runner::fenced_timeout::TimeoutCustodyRefresh;
use mongodb::bson::{serialize_to_bson, Timestamp};

use super::*;
use crate::store::agent_worker_transaction::startup_transaction::{self, Outcome};

impl ScopedTimeout<'_> {
    pub(super) fn filter(&self, timing: StartupTiming) -> Result<Document, SandboxStoreError> {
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

    pub(super) async fn reconcile_update(
        &self,
        context: &OperationContext,
        witness: Document,
        operation_time: Option<Timestamp>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = cma_kit_mongo::guarded::start_unknown_commit_transaction(
            &self.writes.client,
            operation_time,
        )
        .await
        .map_err(write_unavailable)?
        .ok_or_else(unconfirmed_startup_write)?;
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
            match observed {
                Some(row) if open_fields_match(&row, &witness)? => Ok(Confirmed::Replayed(())),
                _ => Err(unconfirmed_startup_write()),
            }
        }
        .await;
        if matches!(&result, Ok(Confirmed::Replayed(()))) {
            return self.confirm_observation(&mut session, ()).await;
        }
        session.abort_guarded().await.map_err(write_unavailable)?;
        result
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

    // formal: blocked — Confirm Applied receiver custody and read the original live rollback row in order. | Guarded MongoDB transaction | Preserve the typed stale fence before reading the exact row. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    async fn read_rollback_custody(
        &self,
        context: &OperationContext,
    ) -> Result<TimeoutCustodyRefresh<ActiveOpLease>, SandboxStoreError> {
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_rollback_lease",
            startup_transaction::cutoff(None),
            &(self, context),
            |&(persistence, context)| {
                (!persistence.startup_context_is_current(context))
                    .then_some(TimeoutCustodyRefresh::Missing)
            },
            |&(persistence, context), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    match persistence.check_typed(context, session).await? {
                        Confirmed::Applied(()) => {}
                        Confirmed::StaleFence => {
                            return Ok((TimeoutCustodyRefresh::StaleFence, false));
                        }
                        Confirmed::Replayed(()) | Confirmed::Superseded => {
                            return Ok((TimeoutCustodyRefresh::Missing, false));
                        }
                    }
                    let Some(row) = persistence
                        .writes
                        .agents
                        .find_one(persistence.filter(StartupTiming::RollingBack)?)
                        .projection(doc! {"op_lease": 1})
                        .session(&mut *session)
                        .await?
                    else {
                        return Ok((TimeoutCustodyRefresh::Missing, false));
                    };
                    let lease = row
                        .get_document("op_lease")
                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    let lease: ActiveOpLease =
                        mongodb::bson::deserialize_from_document(lease.clone())
                            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    if (persistence.scope_is_current)() {
                        Ok((TimeoutCustodyRefresh::Current(lease), true))
                    } else {
                        Ok((TimeoutCustodyRefresh::Missing, false))
                    }
                })
            },
        )
        .await?;
        match attempt.outcome {
            Outcome::Settled(TimeoutCustodyRefresh::Current(_)) if !(self.scope_is_current)() => {
                Ok(TimeoutCustodyRefresh::Missing)
            }
            Outcome::Settled(custody) => Ok(custody),
            Outcome::Deadline => Err(startup_transaction::deadline_error()),
            Outcome::Exhausted(error) | Outcome::Unknown(_, error) => {
                Err(startup_transaction::driver_error(error))
            }
        }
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
        if refusal.as_ref().is_some_and(|refusal| {
            !crate::store::startup_open::matches_worktree_refusal(refusal, context)
        }) {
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

    // formal: core — Select the exact original Open fence before reading the retained request. | cma_operation_runner::fenced_timeout::start_agent_rules::startup_open_lease
    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
        match startup_open_lease(&self.claim.lease.observe()) {
            StartupOpenLease::Dormant => Ok(None),
            StartupOpenLease::InvalidOrigin => Err(SandboxStoreError::Corrupt(
                "Invalid originating Agent fence".into(),
            )),
            StartupOpenLease::Executing(originating_fence) => Ok(Some(StartupOpenMaterial {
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

    // formal: blocked — Read the live rollback lease and retain the typed result. | Guarded MongoDB transaction | Only Current supplies a lease. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    async fn confirmed_rollback_lease(
        &self,
        context: &OperationContext,
    ) -> Result<TimeoutCustodyRefresh<ActiveOpLease>, SandboxStoreError> {
        self.read_rollback_custody(context).await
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

    // formal: blocked — Read the next context for the legacy optional refresh port. | Guarded MongoDB transaction | Only Current supplies a context. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        match self.refresh_timeout_custody(context).await? {
            TimeoutCustodyRefresh::Current(context) => Ok(Some(context)),
            TimeoutCustodyRefresh::Missing => Ok(None),
            TimeoutCustodyRefresh::StaleFence => Err(SandboxStoreError::Conflict),
        }
    }

    // formal: blocked — Refresh the live rollback lease before resumption or terminal proof matching. | MongoDB transaction and receiver fence | The rollback read keeps the stale fence distinct. Executing work retains its candidate for the guarded transition. | sandbox::agent_worker_tests::lifecycle_mongo::startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof
    async fn refresh_timeout_custody(
        &self,
        context: &OperationContext,
    ) -> Result<TimeoutCustodyRefresh, SandboxStoreError> {
        if context.lease.phase != OpExecPhase::FencingRollback {
            return Ok(TimeoutCustodyRefresh::Current(context.clone()));
        }
        match self.read_rollback_custody(context).await? {
            TimeoutCustodyRefresh::Current(lease) => {
                let mut fresh = context.clone();
                fresh.lease = lease;
                if fresh.renews_receiver_operation(context) {
                    Ok(TimeoutCustodyRefresh::Current(fresh))
                } else {
                    Ok(TimeoutCustodyRefresh::Missing)
                }
            }
            TimeoutCustodyRefresh::Missing => Ok(TimeoutCustodyRefresh::Missing),
            TimeoutCustodyRefresh::StaleFence => Ok(TimeoutCustodyRefresh::StaleFence),
        }
    }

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
            |&(persistence, context, _)| {
                (!persistence.startup_context_is_current(context))
                    .then_some((Confirmed::Superseded, None))
            },
            |&(persistence, context, cause), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    match persistence.check_typed(context, session).await? {
                        Confirmed::StaleFence => return Ok(((Confirmed::StaleFence, None), false)),
                        Confirmed::Superseded => return Ok(((Confirmed::Superseded, None), false)),
                        Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
                    }
                    let stored = if let Some(row) = persistence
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
                        Some(StoredStartupRollback {
                            cause: previous,
                            scope_current: (persistence.scope_is_current)(),
                        })
                    } else {
                        None
                    };
                    let (cause, timing) = match startup_rollback_marker(stored, cause) {
                        StartupRollbackMarker::Existing(previous) => {
                            return Ok(((Confirmed::Applied(previous), None), true));
                        }
                        StartupRollbackMarker::Superseded => {
                            return Ok(((Confirmed::Superseded, None), false));
                        }
                        StartupRollbackMarker::Conflict => {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        StartupRollbackMarker::Fresh { cause, clock } => {
                            let timing = match clock {
                                StartupRollbackClock::ExecutionExpired => {
                                    StartupTiming::ExecutionExpired
                                }
                                StartupRollbackClock::Executing => StartupTiming::Executing,
                            };
                            (cause, timing)
                        }
                    };
                    let encoded = serialize_to_bson(&cause)
                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
                    let mut marker =
                        doc! {"op_lease.phase": "fencing_rollback", "op_rollback_cause": encoded};
                    if cause == RollbackCause::EffectRefused {
                        let worktree = persistence.worktree_refusal.get();
                        let skill = worktree
                            .is_none()
                            .then(|| persistence.startup_skill_failure.get())
                            .flatten();
                        match startup_rollback_evidence(cause, worktree, skill) {
                            StartupRollbackEvidence::Worktree(refusal) => {
                                marker.insert(
                                    WORKTREE_REFUSAL,
                                    serialize_to_bson(refusal)
                                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?,
                                );
                            }
                            StartupRollbackEvidence::Skill(failure) => {
                                marker.insert(
                                    SKILL_FAILURE,
                                    serialize_to_bson(failure)
                                        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?,
                                );
                            }
                            StartupRollbackEvidence::None => {}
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
                    match startup_write(confirmed_transition(transition), cause, (cause, marker)) {
                        StartupWrite::Commit { value, witness } => {
                            Ok(((Confirmed::Applied(value), Some(witness)), true))
                        }
                        StartupWrite::Abort(confirmed) => Ok(((confirmed, None), false)),
                    }
                })
            },
        )
        .await?;
        match startup_write_settlement(attempt.outcome) {
            StartupWriteSettlement::Settled(confirmed) => Ok(confirmed),
            StartupWriteSettlement::Deadline => Err(startup_transaction::deadline_error()),
            StartupWriteSettlement::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
            StartupWriteSettlement::Readback((cause, marker)) => Ok(
                match self
                    .reconcile_update(context, marker, attempt.operation_time)
                    .await?
                {
                    Confirmed::Applied(()) => Confirmed::Applied(cause),
                    Confirmed::Replayed(()) => Confirmed::Replayed(cause),
                    Confirmed::StaleFence => Confirmed::StaleFence,
                    Confirmed::Superseded => Confirmed::Superseded,
                },
            ),
        }
    }

    async fn schedule_retry(
        &self,
        context: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let ready_at_ms = match startup_retry_action(
            self.startup_hold.get().copied(),
            ready_at_ms,
            context.lease.deadline_at_ms,
        ) {
            StartupRetryAction::HoldAt(wake_at) => {
                return self
                    .writes
                    .custody
                    .schedule_startup_hold(self.claim, context, wake_at, self.scope_is_current)
                    .await;
            }
            StartupRetryAction::PastDeadline => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Agent retry exceeds deadline",
                ));
            }
            StartupRetryAction::ScheduleAt(ready_at) => ready_at,
        };
        let ready_at = mongodb::bson::DateTime::from_millis(ready_at_ms)
            .try_to_rfc3339_string()
            .map_err(|_| SandboxStoreError::InvalidTransaction("Invalid Agent retry date"))?;
        let attempt = startup_transaction::run_boxed(
            (&self.writes.client, Some(self.writes.ownership.as_ref())),
            &self.claim.lease.owner_member,
            "startup_schedule_retry",
            startup_transaction::cutoff(Some(context.lease.deadline_at_ms)),
            &(self, context, ready_at_ms, &ready_at),
            |&(persistence, context, ..)| {
                (!persistence.startup_context_is_current(context))
                    .then_some((Confirmed::Superseded, None))
            },
            |&(persistence, context, ready_at_ms, ready_at), transaction| {
                Box::pin(async move {
                    let session = transaction.release();
                    let checked = persistence.check_typed(context, session).await?;
                    if checked != Confirmed::Applied(()) {
                        return Ok(((checked, None), false));
                    }
                    let mut filter = persistence.filter(StartupTiming::Executing)?;
                    filter.insert("record.work.attempts", i64::from(context.attempt));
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
                            "$inc": {"record.work.attempts": 1_i64},
                        },
                    )
                    .await?;
                    let confirmed = confirmed_transition(transition);
                    let commit = confirmed == Confirmed::Applied(());
                    let witness = commit.then(|| {
                        doc! {
                            "op_lease.phase": "executing",
                            "op_lease.lease_until_ms": {"$lte": ready_at_ms},
                            "work_ready_at": ready_at,
                            "record.work.ready_at": ready_at,
                            "record.work.attempts": i64::from(context.attempt) + 1,
                        }
                    });
                    Ok(((confirmed, witness), commit))
                })
            },
        )
        .await?;
        match startup_write_settlement(attempt.outcome) {
            StartupWriteSettlement::Settled(confirmed) => Ok(confirmed),
            StartupWriteSettlement::Deadline => Err(startup_transaction::deadline_error()),
            StartupWriteSettlement::DriverError(error) => {
                Err(startup_transaction::driver_error(error))
            }
            StartupWriteSettlement::Readback(witness) => {
                self.reconcile_update(context, witness, attempt.operation_time)
                    .await
            }
        }
    }
}
