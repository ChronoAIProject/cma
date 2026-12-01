//! Prepare and publish the original outcome of one failed lifecycle step.
use std::time::Duration;

use super::effects::{AgentOperationClaim, AgentPurgePlan};
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof, QuiescenceTarget, RollbackCause, TimeoutPersistence,
};
use crate::store::agent_ownership::{FenceError, MongoAgentOwnership};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
};
use cma_am_mongo_primitives::transactions::{
    commit_with, is_transient, CommitFailure, CommitOperation, CommitResolution,
};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::execution_authority;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::AgentStartupClaim;
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, PurgeAgentSlotPayload, PurgeAgentSlotRequest,
    PurgeAgentSlotResponse,
};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};
use mongodb::{Client, ClientSession, Collection};

/// Store-owned publication of an Agent startup failure proved by the receiver.
#[async_trait::async_trait]
pub(crate) trait AgentStartupWriteCustody: Send + Sync {
    /// Confirm R1 under the same claim and reserve newer receiver authority
    /// for this operation's deterministic purge.
    async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        rollback: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError>;

    /// Own the transaction and resolve its outcome before reporting settlement.
    async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &QuiescenceProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

pub(crate) struct AgentStartupWrites {
    client: Client,
    agents: Collection<Document>,
    custody: std::sync::Arc<dyn AgentStartupWriteCustody>,
    ownership: std::sync::Arc<MongoAgentOwnership>,
}

impl AgentStartupWrites {
    pub(crate) fn new(
        client: Client,
        agents: Collection<Document>,
        custody: std::sync::Arc<dyn AgentStartupWriteCustody>,
        ownership: std::sync::Arc<MongoAgentOwnership>,
    ) -> Self {
        Self {
            client,
            agents,
            custody,
            ownership,
        }
    }

    async fn begin(&self) -> Result<ClientSession, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(write_unavailable)?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
            .map_err(write_unavailable)?;
        Ok(session)
    }

    pub(super) async fn server_time_ms(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<i64>, SandboxStoreError> {
        let fence = i64::try_from(claim.lease.op_fence)
            .map_err(|_| SandboxStoreError::Corrupt("Agent fence is outside BSON range".into()))?;
        let mut rows = self
            .agents
            .aggregate([
                doc! {"$match": {
                    "_id": claim.agent.id.as_str(),
                    "status": "starting",
                    "op_lease.op_id": &claim.lease.op_id,
                    "op_lease.op_fence": fence,
                }},
                doc! {"$project": {"_id": 0, "now_ms": {"$toLong": "$$NOW"}}},
            ])
            .await
            .map_err(write_unavailable)?;
        rows.try_next()
            .await
            .map_err(write_unavailable)?
            .map(|row| {
                row.get_i64("now_ms")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            })
            .transpose()
    }
}

fn write_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn write_guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => write_unavailable(error),
        GuardedWriteError::Invalid(error) => SandboxStoreError::Corrupt(error),
    }
}

struct StartupCommit<'a>(&'a mut ClientSession);

impl CommitOperation for StartupCommit<'_> {
    type Error = mongodb::error::Error;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.commit_guarded().await.map_err(Into::into)
    }
}

pub(super) struct ScopedTimeout<'a> {
    pub(super) writes: &'a AgentStartupWrites,
    pub(super) claim: &'a AgentStartupClaim,
    pub(super) scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

pub(super) struct StartupOpenMaterial {
    pub(super) originating_fence: u64,
    pub(super) payload: Option<OpenAgentCompletePayload>,
}

#[derive(Clone, Copy)]
pub(in crate::sandbox) enum StartupTiming {
    Executing,
    ExecutionExpired,
    RollingBack,
}

impl StartupTiming {
    pub(in crate::sandbox) fn clock_filter(self) -> Document {
        let now = doc! {"$toLong": "$$NOW"};
        let mut clock = vec![doc! {"$gt": ["$op_lease.lease_until_ms", &now]}];
        match self {
            Self::Executing => clock.push(doc! {"$lt": [&now, "$op_lease.deadline_at_ms"]}),
            Self::ExecutionExpired => clock.push(doc! {"$gte": [&now, "$op_lease.deadline_at_ms"]}),
            Self::RollingBack => {}
        }
        doc! {"$expr": {"$and": clock}}
    }
}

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
        let revision = i64::try_from(claim.agent.revision)
            .map_err(|_| SandboxStoreError::Corrupt("Invalid startup Agent revision".into()))?;
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "status": "starting",
            "owner": claim.agent.owner.as_str(),
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "revision": revision,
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

    async fn reconcile_update(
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
                .find_one(doc! {"$and": [self.identity_filter()?, witness]})
                .projection(doc! {"_id": 1})
                .session(&mut session)
                .await
                .map_err(write_unavailable)?;
            observed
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

    pub(super) async fn open_material(
        &self,
    ) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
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

    pub(super) async fn pin_open_payload(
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

    pub(super) async fn confirmed_rollback_lease(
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

    pub(super) async fn publish_failed(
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

pub(in crate::sandbox) fn startup_origin_predicate(
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<Bson, SandboxStoreError> {
    let mut fields = serialize_to_document(lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(fields
        .remove("admitted_fence")
        .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})))
}

fn unconfirmed_startup_write() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent startup write outcome is unconfirmed".into())
}

pub(in crate::sandbox) fn confirm_startup_readback<T>(
    commit: CommitResolution<mongodb::error::Error>,
    scope_is_current: bool,
    value: T,
) -> Result<Confirmed<T>, SandboxStoreError> {
    match commit {
        CommitResolution::Committed if scope_is_current => Ok(Confirmed::Replayed(value)),
        CommitResolution::Committed => Ok(Confirmed::Superseded),
        // A failed readback cannot prove that the original write aborted,
        // even when the readback itself is safe to retry.
        CommitResolution::Retry(_) | CommitResolution::Unknown(_) | CommitResolution::Failed(_) => {
            Err(unconfirmed_startup_write())
        }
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

fn can_rebuild(step: AgentWorkStep) -> bool {
    matches!(
        step,
        AgentWorkStep::WaitForWorkspace
            | AgentWorkStep::AddWorktree
            | AgentWorkStep::MaterializeHome
            | AgentWorkStep::OpenConversation
            | AgentWorkStep::PublishReady
    )
}

impl AgentWorker {
    pub(in crate::sandbox) async fn handle_failure(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_failure_with_parents(agent, failure, now, None)
            .await
    }

    pub(in crate::sandbox::agent_worker) async fn handle_context_failure(
        &self,
        context: &AgentContext,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_failure_with_parents(
            agent,
            failure,
            now,
            Some(PublicationParents {
                sandbox: context.sandbox.clone(),
                workspace: context.workspace.clone(),
                worktree: context.worktree.clone(),
            }),
        )
        .await
    }

    // Keep failure publication out of the successful step's stack frame. A
    // step can call this path from several independent error branches.
    #[inline(never)]
    pub(in crate::sandbox::agent_worker) fn handle_failure_with_parents(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        parents: Option<PublicationParents>,
    ) -> impl std::future::Future<Output = Result<(), SandboxStoreError>> + Send + '_ {
        Box::pin(async move {
            if matches!(
                failure.class(),
                "stale_fence" | super::super::inspection_park::INSPECTION_HANDOFF
            ) {
                return Err(SandboxStoreError::Conflict);
            }
            super::super::ledger_telemetry::observe(&failure);
            if agent.work.step == AgentWorkStep::PublishConnection {
                self.retry_connection_failure(&agent, failure, now).await
            } else if failure.retryable || agent.status != AgentStatus::Starting {
                self.retry(agent, failure, now, parents).await
            } else {
                self.fail_startup(agent, failure, now, parents).await
            }
        })
    }

    async fn retry(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        parents: Option<PublicationParents>,
    ) -> Result<(), SandboxStoreError> {
        let delay = self.failure_retry_delay(&agent, &failure);
        let rebuild = can_rebuild(agent.work.step);
        self.retry_at_inner(agent, failure, now, now + delay, rebuild, parents)
            .await
    }

    pub(in crate::sandbox::agent_worker) async fn retry_at(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        ready_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.retry_at_inner(agent, failure, now, ready_at, false, None)
            .await
    }

    async fn retry_at_inner(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        ready_at: SystemTime,
        rebuild: bool,
        parents: Option<PublicationParents>,
    ) -> Result<(), SandboxStoreError> {
        if failure.class() == "stale_fence" {
            return Err(SandboxStoreError::Conflict);
        }
        let telemetry = self.config.work_retry_policy_enabled.then(|| {
            crate::sandbox::work_retry::RetryTelemetry::agent(
                &agent,
                failure.retry_kind(),
                self.retry_decision(&agent, &failure, self.config.retry_delay),
                ready_at,
            )
        });
        self.commit_retry_at(agent, failure, now, ready_at, rebuild, parents)
            .await?;
        if let Some(telemetry) = telemetry {
            telemetry.published();
        }
        Ok(())
    }

    async fn commit_retry_at(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        ready_at: SystemTime,
        rebuild: bool,
        parents: Option<PublicationParents>,
    ) -> Result<(), SandboxStoreError> {
        if failure.is_runtime_hold() {
            return self
                .retry_runtime_hold_at(agent, now, ready_at, failure.is_startup_hold())
                .await;
        }
        if self.retry_marked_capacity_at(&agent, now, ready_at).await? {
            return Ok(());
        }
        if self
            .retry_repeated_failure_at(&agent, &failure, now, ready_at)
            .await?
        {
            return Ok(());
        }
        if rebuild && failure.observation.is_none() {
            let typed = failure.typed();
            // Failure retries must be due strictly after publication at whole-second precision.
            let retry_delay = ready_at
                .duration_since(now)
                .unwrap_or_default()
                .max(Duration::from_secs(1));
            return self
                .publish_lifecycle_work(agent, parents, now, |agent, at, parents| {
                    let typed = typed.clone();
                    async move {
                        // Parent reads and known-abort retries advance publication time.
                        // Keep the selected interval after that committed timestamp.
                        let mutation = self.retry_proposal(agent, typed, at, at + retry_delay)?;
                        self.commit_lifecycle_publication(mutation, parents).await
                    }
                })
                .await;
        }
        let mutation = self.retry_proposal(agent, failure.typed(), now, ready_at)?;
        match failure.observation {
            Some(observed) => {
                self.dependencies
                    .store
                    .commit_agent_work_retry(mutation, observed)
                    .await
            }
            None => self.dependencies.store.commit_agent_work(mutation).await,
        }
    }

    fn retry_proposal(
        &self,
        mut agent: Agent,
        failure: TypedFailure,
        now: SystemTime,
        ready_at: SystemTime,
    ) -> Result<AgentWorkMutation, SandboxStoreError> {
        let expected = agent.revision;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let step = agent.work.step;
        let stamp = rfc3339_at(now);
        agent
            .work
            .retry(&self.config.holder, fence, rfc3339_at(ready_at))
            .map_err(|_| SandboxStoreError::Conflict)?;
        agent.updated_at = stamp.clone();
        agent.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
        bump_log_sequence(&mut agent, 1)?;
        Ok(AgentWorkMutation {
            expected_agent_revision: expected,
            holder: self.config.holder.clone(),
            fence,
            agent,
            worktree: None,
            appended_at: stamp,
            sandbox_event: None,
            agent_logs: vec![AgentLogKind::WorkStepFailed { step, failure }],
        })
    }

    async fn fail_startup(
        &self,
        agent: Agent,
        failure: WorkerFailure,
        now: SystemTime,
        parents: Option<PublicationParents>,
    ) -> Result<(), SandboxStoreError> {
        let rejected_lineage = if failure.class() == "agent_lineage_invalid" {
            if parents.is_some()
                || agent
                    .work
                    .cleanup_debt
                    .iter()
                    .any(|debt| debt.step == agent.work.step)
            {
                return Err(SandboxStoreError::Conflict);
            }
            Some(
                failure
                    .rejected_lineage
                    .as_deref()
                    .copied()
                    .ok_or(SandboxStoreError::Conflict)?,
            )
        } else {
            None
        };
        let typed = failure.typed();
        let mut worktree = match &parents {
            Some(parents) => parents.worktree.clone(),
            None => self
                .dependencies
                .store
                .get_worktree(&agent.worktree_id)
                .await?
                .ok_or(SandboxStoreError::NotFound)?,
        };
        if rejected_lineage.is_some_and(|proof| proof.worktree_revision != worktree.revision) {
            return Err(SandboxStoreError::Conflict);
        }
        let versioned = if worktree.status == WorktreeStatus::Creating {
            let expected_revision = worktree.revision;
            worktree
                .transition(WorktreeStatus::Failed)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Some(VersionedWorktree {
                expected_revision,
                worktree,
            })
        } else {
            None
        };
        let id = agent.id.clone();
        let runtime_generation = agent.conversation.runtime_generation;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        if rejected_lineage.is_none() && !can_rebuild(agent.work.step) {
            let mutation = self.startup_failure_proposal(agent, typed, versioned, now)?;
            self.dependencies
                .registry
                .fence(&id, runtime_generation, fence);
            return self.dependencies.store.commit_agent_work(mutation).await;
        }
        let publish = |agent, at, parents| {
            let typed = typed.clone();
            let worktree = versioned.clone();
            async move {
                let mutation = self.startup_failure_proposal(agent, typed, worktree, at)?;
                self.commit_lifecycle_publication(mutation, parents).await
            }
        };
        if let Some(rejection) = rejected_lineage {
            self.publish_rejected_lineage(agent, rejection, now, publish)
                .await?;
        } else {
            self.publish_lifecycle_work(agent, parents, now, publish)
                .await?;
        }
        self.dependencies
            .registry
            .fence(&id, runtime_generation, fence);
        Ok(())
    }

    fn startup_failure_proposal(
        &self,
        mut agent: Agent,
        typed: TypedFailure,
        worktree: Option<VersionedWorktree>,
        now: SystemTime,
    ) -> Result<AgentWorkMutation, SandboxStoreError> {
        let expected = agent.revision;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let step = agent.work.step;
        let stamp = rfc3339_at(now);
        if matches!(
            step,
            AgentWorkStep::OpenConversation | AgentWorkStep::PublishReady
        ) {
            if let Some(first) = agent.conversation.first_message.as_mut() {
                first
                    .fail_startup(stamp.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            }
        }
        agent
            .work
            .advance(
                &self.config.holder,
                fence,
                AgentWorkStep::None,
                stamp.clone(),
            )
            .map_err(|_| SandboxStoreError::Conflict)?;
        agent
            .fail(typed.clone(), stamp.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        bump_log_sequence(&mut agent, 1)?;
        let id = agent.id.clone();
        Ok(AgentWorkMutation {
            expected_agent_revision: expected,
            holder: self.config.holder.clone(),
            fence,
            agent,
            worktree,
            appended_at: stamp,
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: id,
                from: AgentStatus::Starting,
                to: AgentStatus::Failed,
            }),
            agent_logs: vec![AgentLogKind::WorkStepFailed {
                step,
                failure: typed,
            }],
        })
    }
}

impl AgentOperationClaim {
    pub(super) async fn purge(
        &self,
        worker: &AgentWorker,
        persistence: &ScopedTimeout<'_>,
        rollback: &OperationContext,
    ) -> Result<Option<Confirmed<QuiescenceProof>>, ExecError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            ..
        } = &rollback.quiescence_target
        else {
            return Err(ExecError::MismatchedProof);
        };
        let scope_is_current = persistence.scope_is_current;
        if !scope_is_current() {
            return Ok(Some(Confirmed::Superseded));
        }
        let plan = persistence
            .writes
            .custody
            .reserve_startup_purge(persistence.claim, rollback, scope_is_current)
            .await?;
        if !scope_is_current() {
            return Ok(Some(Confirmed::Superseded));
        }
        let Some(plan) = plan else {
            return Ok(None);
        };
        if plan.authority_fence <= *authority_fence
            || !self.matches_provenance(&plan.provenance, plan.authority_fence)
        {
            return Err(ExecError::MismatchedProof);
        }
        let key = rollback.quiescence_key();
        let request = PurgeAgentSlotRequest::new_v4(
            plan.authority_fence,
            PurgeAgentSlotPayload {
                rt_op_id: key.as_str().to_owned(),
                slot: layer3_adapter::AgentSlot::new(slot),
                worktree: Some(self.worktree.clone()),
            },
            plan.provenance,
        );
        let runtime = match self.inspect_claimed_runtime(worker).await {
            Ok(runtime) => runtime,
            Err(error) => return Ok(purge_refusal(error)),
        };
        let Some(mut startup) = self.startup.as_deref().cloned() else {
            return Err(ExecError::MismatchedProof);
        };
        startup.lease.phase = OpExecPhase::FencingRollback;
        let custody = worker
            .dependencies
            .store
            .startup_custody(&startup, None)
            .await?;
        if custody.is_none() {
            return Ok(Some(Confirmed::StaleFence));
        }
        if !scope_is_current() {
            return Ok(Some(Confirmed::Superseded));
        }
        let reply = match worker
            .dependencies
            .adapter
            .purge_agent_slot(&runtime, &request)
            .await
        {
            Ok(reply) => reply,
            Err(error) => return Ok(purge_refusal(error)),
        };
        Self::verify_purge_reply(rollback, plan.authority_fence, reply)
            .map(Confirmed::Applied)
            .map(Some)
    }

    pub(in crate::sandbox) fn verify_purge_reply(
        rollback: &OperationContext,
        dispatched_fence: u64,
        reply: PurgeAgentSlotResponse,
    ) -> Result<QuiescenceProof, ExecError> {
        let QuiescenceTarget::AgentSlot {
            runtime_id,
            boot_id,
            slot,
            ..
        } = &rollback.quiescence_target
        else {
            return Err(ExecError::MismatchedProof);
        };
        if reply.authority_fence != dispatched_fence
            || reply.receipt.rt_op_id != rollback.quiescence_key().as_str()
            || reply.receipt.slot.as_str() != slot
        {
            return Err(ExecError::MismatchedProof);
        }
        QuiescenceProof::confirm(
            rollback,
            QuiescenceEvidence::AgentSlot {
                authority: QuiescenceAuthority {
                    action_key: reply.receipt.rt_op_id,
                    runtime_generation: rollback.runtime_generation,
                    owner_member: rollback.lease.owner_member.clone(),
                    owner_epoch: rollback.owner_epoch,
                },
                runtime_id: runtime_id.clone(),
                boot_id: boot_id.clone(),
                slot: slot.clone(),
                authority_fence: reply.authority_fence,
                surviving_processes: 0,
            },
        )
        .ok_or(ExecError::MismatchedProof)
    }
}

pub(in crate::sandbox) fn purge_refusal(error: AdapterError) -> Option<Confirmed<QuiescenceProof>> {
    match error {
        AdapterError::StaleFence { .. } => Some(Confirmed::StaleFence),
        AdapterError::AccessRevoked => Some(Confirmed::Superseded),
        _ => None,
    }
}
#[async_trait::async_trait]
impl AgentStartupWriteCustody
    for crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody
{
    async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        rollback: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
        use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};

        let QuiescenceTarget::AgentSlot { boot_id, .. } = &rollback.quiescence_target else {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent rollback requires a slot target",
            ));
        };
        let home_identity = claim
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Agent rollback requires its original home",
            ))?
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;

        let fence = self
            .reserve_startup_purge(claim, rollback, scope_is_current)
            .await?;
        Ok(fence.map(|authority_fence| AgentPurgePlan {
            authority_fence,
            provenance: MutationProvenance {
                originating_fence: claim.lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: rollback.sandbox_id.to_string(),
                    generation: rollback.runtime_generation,
                    home_identity,
                    boot_id: boot_id.clone(),
                },
                workspace_id: Some(claim.workspace.id.to_string()),
            },
        }))
    }

    async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &QuiescenceProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.publish_failed_startup(claim, context, proof, cause, scope_is_current)
            .await
    }
}
