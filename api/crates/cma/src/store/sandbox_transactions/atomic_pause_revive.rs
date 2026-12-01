//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
    PreemptionOutcome, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    OpExecPhase, SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxEventKind, SandboxReviveCause, SandboxWorkStep, Worktree,
};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::RuntimeTransitionPermit;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

/// A caller that admits a Paused image update supplies its authorized target,
/// as well as the operation identity its request receipt will retain.
pub(in crate::store) struct SameImageRevive<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
    pub pending_followup_update: Option<&'a str>,
}

pub(in crate::store) struct RetainedPause<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub at: &'a str,
    pub cause: RetainedPauseCause<'a>,
    pub notice: Option<String>,
}

pub(in crate::store) enum RetainedPauseCause<'a> {
    Manual,
    Inactivity { eligible_at: &'a str },
    SpendStop,
}

/// The boot and payload that are authorized to receive one retained reopen.
/// A renewed lease can repeat this dispatch. A replacement boot cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::store) struct ReviveBatchDispatch {
    pub runtime_id: String,
    pub boot_id: String,
    pub home_identity: String,
    pub payload_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviveCredentialRenewal {
    generation: u64,
    scope_sha256: String,
}

impl ReviveCredentialRenewal {
    fn admitted(row: &Document, sandbox: &Sandbox) -> Result<Option<u64>, ApplyError> {
        let Some(value) = row
            .get("op_revive_credential_renewal")
            .filter(|value| *value != &Bson::Null)
        else {
            return Ok(None);
        };
        let renewal: Self = bson::deserialize_from_bson(value.clone())
            .map_err(|error| corrupt(error.to_string()))?;
        if sandbox.credential.next_generation() != Some(renewal.generation)
            || renewal.scope_sha256 != Self::scope_fingerprint(sandbox)?
        {
            return Err(conflict());
        }
        Ok(Some(renewal.generation))
    }

    fn capture(sandbox: &Sandbox, deadline_at_ms: i64) -> Result<Option<Self>, ApplyError> {
        let credential = &sandbox.credential;
        if !credential.source.is_managed() {
            return Ok(None);
        }
        let deadline = u64::try_from(deadline_at_ms.div_euclid(1_000)).map_err(|_| conflict())?;
        let current_is_usable = credential
            .current
            .as_ref()
            .and_then(|current| layer2_core::seconds_from_rfc3339(&current.expires_at))
            .is_some_and(|expires_at| expires_at > deadline);
        if current_is_usable && !sandbox.needs_service_access_credential() {
            return Ok(None);
        }
        Ok(Some(Self {
            generation: credential.next_generation().ok_or_else(conflict)?,
            scope_sha256: Self::scope_fingerprint(sandbox)?,
        }))
    }

    fn scope_fingerprint(sandbox: &Sandbox) -> Result<String, ApplyError> {
        let credential = &sandbox.credential;
        layer2_core::profiles::content_digest(&(
            &credential.source,
            credential.effective_reaches(),
            credential.selected_connection(),
            credential.service_access_generation_floor(),
        ))
        .map_err(|error| corrupt(error.to_string()))
    }
}

pub(crate) struct RetainedReviveInputs {
    pub(crate) lease: ActiveOpLease,
    pub(crate) sandbox: Sandbox,
    pub(crate) slots: Vec<(Agent, Worktree)>,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
    pub(crate) credential_renewal: Option<u64>,
}

pub(crate) struct CurrentRevivePublication {
    pub(crate) lease: ActiveOpLease,
    pub(crate) sandbox: Sandbox,
    pub(crate) agents: Vec<layer2_core::sandbox::Agent>,
    pub(crate) runtime: layer3_adapter::RuntimeHandle,
    pub(crate) receiver: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(crate) credential_renewal: Option<u64>,
}

enum RetainedPermit {
    Forward,
    ReviveRollback,
}

impl MongoSandboxStore {
    pub(crate) async fn publish_retained_pause_cancellation(
        &self,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::agent_commands::binding::PauseAdmission;
        use crate::store::agent_log_segments::{read_format, transaction_scope::TransactionScope};
        use crate::store::agents::read_agent;
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer2_core::sandbox::AgentStatus;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || !proof.matches(ctx)
        {
            return Ok(Confirmed::Superseded);
        }
        let id = ctx.resource_id();
        let encode = |err: bson::error::Error| SandboxStoreError::Corrupt(err.to_string());
        let encoded_proof = bson::serialize_to_bson(proof.observation()).map_err(encode)?;
        let encoded_cause = bson::serialize_to_bson(&cause).map_err(encode)?;
        let phase = OpExecPhase::FencingRollback;
        let mut in_flight =
            sandbox_phase_filter(SandboxStatus::Pausing.as_str(), ctx, phase, true)?;
        in_flight.insert("op_rollback_cause", encoded_cause.clone());
        let mut replay = sandbox_phase_filter(SandboxStatus::Active.as_str(), ctx, phase, false)?;
        replay.insert("op_rollback_cause", encoded_cause);
        replay.insert("op_rollback_proof", encoded_proof);

        let phases = self.sandbox_phases(SandboxStatus::Pausing.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            match self.retained_publication_fence(&mut scope, ctx).await? {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let Some(row) = scope.find_one(&self.sandboxes, in_flight)
                .await.map_err(ApplyError::Driver)? else {
                let recorded = scope.find_projected(&self.sandboxes, replay, doc! {"_id": 1})
                    .await.map_err(ApplyError::Driver)?.is_some();
                return Ok(if recorded { Confirmed::Replayed(()) } else { Confirmed::Superseded });
            };
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let next = prepare(&current).map_err(ApplyError::Domain)?;
            let children = self.retained_agents_in_scope(
                &mut scope,
                doc! {
                    "sandbox_id": id,
                    "status": "paused",
                    "op_lease.op_kind": "pause_sandbox",
                    "op_lease.op_id": &ctx.lease.op_id,
                },
            ).await?;
            let mut legacy = Vec::new();
            let mut parked = Vec::new();
            let mut events = vec![SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            }];
            for row in &children {
                let agent = read_agent(row).map_err(ApplyError::Domain)?;
                if agent.sandbox_id != current.id || agent.owner != current.owner {
                    return Err(conflict());
                }
                let change = cancel_paused_agent(&agent, ctx.runtime_generation, at)?;
                events.push(SandboxEventKind::AgentStatusChanged {
                    agent_id: agent.id.clone(),
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                });
                parked.push(agent.id.to_string());
                if read_format(row).map_err(ApplyError::Domain)?.is_some() {
                    self.publish_retained_agent_in_scope(
                        &mut scope, &ctx.lease, &agent, &change, at, true,
                    ).await?;
                } else {
                    legacy.push((row, agent, change));
                }
            }
            let mutation = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            let write = phases.prepare_phase_r(
                ctx,
                proof,
                cause,
                doc! {"$set": mutation, "$unset": {"op_retry_at_ms": ""}},
                doc! {
                    "parked_agents": parked,
                    "events": bson::serialize_to_bson(&events).map_err(encode)
                        .map_err(ApplyError::Domain)?,
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let session = scope.release();
            let applied = phases.publish_terminal_in_session(&write, session).await?;
            if applied != Confirmed::Applied(()) {
                return Ok(applied);
            }
            for (row, agent, change) in legacy {
                self.publish_legacy_retained_agent(session, row, &agent, &change, at).await?;
            }
            let released_commands = self.release_cancelled_pause(
                session,
                PauseAdmission { sandbox_id: &next.id, lease: &ctx.lease },
            ).await.map_err(command_apply_error)?;
            crate::store::sandbox_usage::save::record_saved(
                self, session, &next, current.revision,
            ).await?;
            for event in events {
                crate::store::sandbox_events::append_in_transaction(
                    self, session, &next.id, at.to_owned(), event,
                ).await?;
            }
            terminal = Some((write, released_commands));
            Ok(Confirmed::Applied(()))
        }.await;
        let (write, released_commands) = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(result)) => result,
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        let result = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Confirmed::Applied(()),
            CommitOutcome::Unknown(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await?
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                return Err(db_unavailable(error));
            }
        };
        if let Some(wake) = self
            .agent_command_admitted
            .as_ref()
            .filter(|_| released_commands > 0)
        {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        Ok(result)
    }

    async fn retained_publication_fence(
        &self,
        scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
        ctx: &OperationContext,
    ) -> Result<FenceCheck, ApplyError> {
        let expected = signed(ctx.lease.op_fence, "operation fence").map_err(corrupt)?;
        let row = scope
            .find_projected(
                &self.sandboxes,
                doc! {"_id": ctx.resource_id()},
                doc! {"op_lease.op_fence": 1},
            )
            .await
            .map_err(ApplyError::Driver)?;
        match row.as_ref().and_then(|row| row.get("op_lease")) {
            None | Some(Bson::Null) => Ok(FenceCheck::Superseded),
            Some(Bson::Document(lease)) => match lease.get("op_fence") {
                Some(current) if numeric_matches(current, expected) => Ok(FenceCheck::Current),
                Some(Bson::Int32(_) | Bson::Int64(_)) => Ok(FenceCheck::StaleFence),
                _ => Err(corrupt("Sandbox operation fence is not an integer".into())),
            },
            Some(_) => Err(corrupt("Sandbox operation lease is not a document".into())),
        }
    }

    pub(crate) async fn publish_rolled_back_revive(
        &self,
        custody: &crate::store::MongoSandboxCredentialStore,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        failure: layer2_core::sandbox::agent_io::CommandFailure,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::agent_commands::binding::{CommandReviveOperation, ReviveSettlement};
        use crate::store::outbox_debts::{
            CredentialTarget, DebtResource, DebtWriter, Origin, PendingIntent, WriterError,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ReviveIssuanceDisposition;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
            return Ok(Confirmed::Superseded);
        }
        let phase = OpExecPhase::FencingRollback;
        let encoded_cause = bson::serialize_to_bson(&cause)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut current = sandbox_phase_filter(SandboxStatus::Reviving.as_str(), ctx, phase, true)?;
        current.insert("op_rollback_cause", encoded_cause.clone());
        let mut replay = sandbox_phase_filter(SandboxStatus::Paused.as_str(), ctx, phase, false)?;
        replay.insert("op_rollback_cause", encoded_cause);
        replay.insert("op_revive_rollback_sha256", proof_sha256);

        let phases = self.sandbox_phases(SandboxStatus::Reviving.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let Some(row) = self
                .sandboxes
                .find_one(current.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return if self
                    .sandboxes
                    .find_one(replay.clone())
                    .projection(doc! {"_id": 1})
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let previous = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let mut next = prepare(&previous).map_err(ApplyError::Domain)?;
            let mut credential_target = None;
            if let Some(generation) = ReviveCredentialRenewal::admitted(&row, &previous)? {
                credential_target = match custody
                    .revive_issuance_for_rollback(&mut session, &previous, ctx, generation)
                    .await?
                {
                    ReviveIssuanceDisposition::NoDispatch => None,
                    ReviveIssuanceDisposition::Accepted { provider_identity, provider_key_id } => {
                        Some(CredentialTarget::Key { provider_identity, provider_key_id })
                    }
                    ReviveIssuanceDisposition::Unknown { mint_op_id, provider_identity, request_digest } => {
                        Some(CredentialTarget::Mint { mint_op_id, provider_identity, request_digest })
                    }
                };
                if credential_target.is_some() {
                    next.credential.key_generation = generation;
                    next.validate().map_err(|error| corrupt(error.to_string()))?;
                }
            }
            let unpaused = self.agents.find_one(doc! {
                "sandbox_id": previous.id.as_str(),
                "status": {"$in": ["starting", "ready", "working", "waiting_approval"]},
            })
            .projection(doc! {"_id": 1})
            .session(&mut session)
            .await
            .map_err(ApplyError::Driver)?;
            if unpaused.is_some() {
                return Err(conflict());
            }
            let agents = self.read_paused_revive_agents(&previous, &mut session).await?;
            let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            fields.insert("op_revive_rollback_sha256", proof_sha256);
            fields.remove("pending_followup_update");
            let paused_agents = agents.iter().map(|agent| agent.id.as_str())
                .collect::<Vec<_>>();
            let event = SandboxEventKind::StatusChanged {
                from: previous.status,
                to: next.status,
            };
            let encode = |error: bson::error::Error| corrupt(error.to_string());
            let write = phases.prepare_phase_r(
                ctx,
                proof,
                cause,
                doc! {"$set": fields, "$unset": {
                    "pending_followup_update": "",
                    "op_retry_at_ms": "",
                    "op_revive_credential_renewal": "",
                }},
                doc! {
                    "wake_failure": bson::serialize_to_bson(&failure).map_err(encode)?,
                    "paused_agents": paused_agents,
                    "event": bson::serialize_to_bson(&event).map_err(encode)?,
                    "credential_target": bson::serialize_to_bson(&credential_target).map_err(encode)?,
                    "previous_revision": signed(previous.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let outcome = phases.publish_terminal_in_session(&write, &mut session).await?;
            if outcome != Confirmed::Applied(()) {
                return Ok(outcome);
            }
            if let Some(target) = credential_target {
                let origin = Origin {
                    resource: DebtResource::Sandbox(previous.id.clone()),
                    sandbox_id: previous.id.clone(),
                    owner_id: previous.owner.clone(),
                    op_id: ctx.lease.op_id.clone(),
                    op_fence: ctx.lease.originating_fence(),
                    write_fence: ctx.lease.op_fence,
                };
                let now_ms = phases.server_time_ms().await.map_err(ApplyError::Domain)?;
                self.outbox_debts()
                    .upsert_pending(
                        &mut session,
                        &origin,
                        &[PendingIntent::CredentialRevoke(vec![target])],
                        now_ms,
                    )
                    .await
                    .map_err(|error| match error {
                        WriterError::Mongo(error) => ApplyError::Driver(error),
                        WriterError::StaleFence | WriterError::Superseded => conflict(),
                        error => corrupt(error.to_string()),
                    })?;
            }
            for agent in &agents {
                self.settle_revive(
                    &mut session,
                    CommandReviveOperation {
                        sandbox_id: &previous.id,
                        op_id: &ctx.lease.op_id,
                        op_fence: ctx.lease.op_fence,
                    },
                    &agent.id,
                    SandboxStatus::Paused,
                    ReviveSettlement::Failed(failure.clone()),
                )
                .await
                .map_err(command_apply_error)?;
            }
            crate::store::sandbox_usage::save::record_saved(
                self,
                &mut session,
                &next,
                previous.revision,
            )
            .await?;
            crate::store::sandbox_events::append_in_transaction(
                self,
                &mut session,
                &next.id,
                failure.at,
                event,
            )
            .await?;
            terminal = Some(write);
            Ok(Confirmed::Applied(()))
        }
        .await;
        let result = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(write)) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Confirmed::Applied(()),
                    CommitOutcome::Unknown(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await?
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(db_unavailable(error));
                    }
                }
            }
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.sandbox_admitted.notify_one();
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            cause = ?cause,
            receipt_sha256 = %proof_sha256,
            "Revive rollback publication confirmed"
        );
        Ok(result)
    }

    /// Build the batch from one fenced snapshot. A dispatched batch reuses
    /// the original deletion set even if a removal has since queued another.
    pub(crate) async fn read_retained_revive_inputs(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedReviveInputs>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use crate::store::worktrees::read_worktree;
        use layer2_core::sandbox::WorktreeStatus;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let captured = async {
            if check_fence(
                &self.sandboxes,
                &mut session,
                ctx.resource_id(),
                ctx.lease.op_fence,
            )
            .await
            .map_err(guarded_error)?
                != FenceCheck::Current
            {
                return Ok(None);
            }
            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert(
                "$and",
                [doc! {
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                }],
            );
            let Some(row) = self
                .sandboxes
                .find_one(predicate)
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(None);
            };
            let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let retained = sandbox
                .lifecycle
                .suspended_runtime
                .as_ref()
                .ok_or_else(conflict)?;
            if sandbox.lifecycle.runtime_generation_high_water != ctx.runtime_generation
                || row.get_str("runtime_image").ok() != Some(retained.runtime_version.as_str())
            {
                return Err(corrupt(
                    "Op 7 pins disagree with the retained runtime".into(),
                ));
            }
            let lease =
                bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
            let credential_renewal = ReviveCredentialRenewal::admitted(&row, &sandbox)?;
            let tombstones = match row.get("op_revive_dispatch") {
                Some(value) => {
                    bson::deserialize_from_bson::<ReviveBatchDispatch>(value.clone())
                        .map_err(|error| corrupt(error.to_string()))?
                        .tombstones
                }
                None => {
                    self.read_retained_reopen_tombstones(&mut session, &sandbox, ctx.lease.op_fence)
                        .await?
                }
            };
            let agents = self
                .read_paused_revive_agents(&sandbox, &mut session)
                .await?;
            let mut slots = Vec::with_capacity(agents.len());
            for agent in agents {
                let row = self
                    .worktrees
                    .find_one(doc! {
                        "_id": agent.worktree_id.as_str(),
                        "sandbox_id": sandbox.id.as_str(),
                        "workspace_id": agent.workspace_id.as_str(),
                        "owner": sandbox.owner.as_str(),
                        "status": "ready",
                    })
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .ok_or_else(conflict)?;
                let worktree = read_worktree(&row).map_err(ApplyError::Domain)?;
                if worktree.status != WorktreeStatus::Ready
                    || worktree.agent_id.as_ref() != Some(&agent.id)
                {
                    return Err(conflict());
                }
                slots.push((agent, worktree));
            }
            Ok(Some(RetainedReviveInputs {
                lease,
                sandbox,
                slots,
                tombstones,
                credential_renewal,
            }))
        }
        .await;
        session.abort_guarded().await.map_err(db_unavailable)?;
        captured.map_err(domain_error)
    }

    async fn read_paused_revive_agents(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, ApplyError> {
        use crate::store::agents::read_agent;
        use layer2_core::sandbox::{store::MAX_SANDBOX_LIFECYCLE_AGENTS, AgentStatus};

        let mut cursor = self
            .agents
            .find(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "status": "paused",
            })
            .sort(doc! {"_id": 1})
            .limit(MAX_SANDBOX_LIFECYCLE_AGENTS as i64 + 1)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut agents = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(ApplyError::Driver)?;
            if agents.len() == MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(corrupt("too many Agents for retained Revive".into()));
            }
            let agent = read_agent(&row).map_err(ApplyError::Domain)?;
            if agent.sandbox_id != sandbox.id
                || agent.owner != sandbox.owner
                || agent.status != AgentStatus::Paused
            {
                return Err(conflict());
            }
            agents.push(agent);
        }
        Ok(agents)
    }

    /// Stage the parent of Op 6 in the session used to settle its children.
    /// Inactivity and SpendStop callers must fence their policy and quiet-work
    /// evidence in that same session before committing.
    pub(in crate::store) async fn stage_retained_pause(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Pause)
            .await?;
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let pausing = self
            .stage_retained_pause_parent(session, expected, &row, request, &lease)
            .await?;
        Ok((pausing, lease))
    }

    async fn stage_retained_pause_parent(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        row: &Document,
        request: RetainedPause<'_>,
        lease: &ActiveOpLease,
    ) -> Result<Sandbox, ApplyError> {
        let (cause, eligible_at) = match request.cause {
            RetainedPauseCause::Manual => ("manual", Bson::Null),
            RetainedPauseCause::Inactivity { eligible_at } => {
                let at = layer2_core::seconds_from_rfc3339(request.at).ok_or_else(conflict)?;
                if layer2_core::seconds_from_rfc3339(eligible_at).is_none_or(|time| time > at)
                    || expected.profile.always_on == Some(true)
                {
                    return Err(conflict());
                }
                ("inactivity", Bson::from(eligible_at))
            }
            RetainedPauseCause::SpendStop => ("spend_stop", Bson::Null),
        };
        let runtime = expected.runtime.as_ref().ok_or_else(conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(conflict)?;
        let generation = signed(generation, "runtime generation").map_err(corrupt)?;
        if runtime.runtime_version.is_empty()
            || row
                .get("runtime_generation")
                .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, generation))
        {
            return Err(conflict());
        }
        let mut next = expected.clone();
        next.begin_pause(request.at.into(), request.notice)
            .map_err(|_| conflict())?;
        next.work.step = SandboxWorkStep::None;
        if self
            .legacy_reuse_blocks_quiescence(expected, &next, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(conflict());
        }
        let mut fields = retained_operation_fields(row, &next, request.owner_epoch)?;
        fields.insert("runtime_generation", generation);
        fields.insert("runtime_image", &runtime.runtime_version);
        fields.insert("op_pause_cause", cause);
        fields.insert("op_pause_eligible_at", eligible_at);
        let original = crate::sandbox::worker::fenced_timeout::QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().ok_or_else(conflict)?,
            home_identity: next
                .retained_home_recovery()
                .ok_or_else(conflict)?
                .home_identity
                .clone(),
        };
        fields.insert(
            "op_quiescence_target",
            bson::serialize_to_bson(&original).map_err(|error| corrupt(error.to_string()))?,
        );
        fields.insert("op_revive_credential_renewal", Bson::Null);
        next.hydrate_operation_lease(Some(lease.clone()));
        self.stage_retained_operation(session, expected, &next, lease, fields)
            .await?;
        Ok(next)
    }

    /// Recover the original provider version or reserve the proposed version
    /// before the first runtime mutation. Only the committed version can be used.
    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, RetainedPermit::Forward)
            .await
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, RetainedPermit::ReviveRollback)
            .await
    }

    async fn retained_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: RetainedPermit,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer3_adapter::RuntimeTransitionAction;

        let (status, source, action, effect) = match (&purpose, ctx.lease.op_kind) {
            (RetainedPermit::Forward, MajorOpKind::PauseSandbox) => (
                SandboxStatus::Pausing,
                expected.runtime.as_ref(),
                RuntimeTransitionAction::Suspend,
                "pause.suspend",
            ),
            (RetainedPermit::Forward, MajorOpKind::ReviveSandbox) => (
                SandboxStatus::Reviving,
                expected.lifecycle.suspended_runtime.as_deref(),
                RuntimeTransitionAction::Resume,
                "revive.resume",
            ),
            (RetainedPermit::ReviveRollback, MajorOpKind::ReviveSandbox)
                if ctx.lease.phase == OpExecPhase::FencingRollback
                    && ctx.runtime_generation
                        == expected.lifecycle.runtime_generation_high_water =>
            {
                (
                    SandboxStatus::Reviving,
                    expected.lifecycle.suspended_runtime.as_deref(),
                    RuntimeTransitionAction::Suspend,
                    "revive.rollback_suspend",
                )
            }
            _ => return Ok(Confirmed::Superseded),
        };
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != expected.id
            || !matches!(
                ctx.lease.phase,
                OpExecPhase::Executing | OpExecPhase::FencingRollback
            )
            || (matches!(purpose, RetainedPermit::Forward)
                && proposed.is_some()
                && ctx.lease.phase != OpExecPhase::Executing)
        {
            return Ok(Confirmed::Superseded);
        }
        let source = source.ok_or(SandboxStoreError::Conflict)?;
        let (field, provider_generation) = match purpose {
            RetainedPermit::Forward => {
                ("op_runtime_transition_permit", source.provision_generation)
            }
            RetainedPermit::ReviveRollback => (
                "op_revive_rollback_suspend_permit",
                Some(ctx.runtime_generation),
            ),
        };
        let controller = expected
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let key = ctx.keys().supervisor_operation_key(effect);
        let validate = |permit: &RuntimeTransitionPermit| -> Result<(), ApplyError> {
            if permit.operation_id != key.as_str()
                || permit.action != action
                || permit.runtime.0 != source.runtime_id
                || Some(permit.generation) != provider_generation
                || permit.controller_uid != controller.sandbox_uid
                || permit.resource_version.is_empty()
            {
                return Err(conflict());
            }
            Ok(())
        };
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let mut predicate = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)
                .map_err(ApplyError::Domain)?;
            if ctx.lease.phase == OpExecPhase::Executing {
                predicate.insert(
                    "$and",
                    [doc! {
                        "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                    }],
                );
            }
            let Some(row) = self
                .sandboxes
                .find_one(predicate.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if !retained_snapshot_matches(&row, expected)? {
                return Ok(Confirmed::Superseded);
            }
            if row.get_str("runtime_image").ok() != Some(source.runtime_version.as_str()) {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime".into(),
                ));
            }
            if let Some(value) = row.get(field) {
                let permit = bson::deserialize_from_bson::<RuntimeTransitionPermit>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
                validate(&permit)?;
                return Ok(Confirmed::Replayed(Some(permit)));
            }
            let Some(permit) = proposed else {
                return Ok(Confirmed::Replayed(None));
            };
            validate(permit)?;
            let encoded =
                bson::serialize_to_bson(permit).map_err(|error| corrupt(error.to_string()))?;
            match transition_with_fence_where(
                &self.sandboxes,
                &mut session,
                id,
                ctx.lease.op_fence,
                status.as_str(),
                predicate,
                doc! {"$set": {field: encoded}},
            )
            .await
            .map_err(guarded_error)?
            {
                TransitionOutcome::Applied => Ok(Confirmed::Applied(Some(permit.clone()))),
                TransitionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                TransitionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }
        .await;
        match staged {
            Ok(Confirmed::Applied(permit)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(permit)),
                CommitOutcome::Unknown(error) => {
                    let mut replay =
                        sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
                    if ctx.lease.phase == OpExecPhase::Executing {
                        replay.insert("$and", [executing_before_deadline()]);
                    }
                    replay.insert(
                        field,
                        bson::serialize_to_bson(&permit)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    self.read_sandbox_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(permit))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(db_unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                outcome.map_err(domain_error)
            }
        }
    }

    /// Finish a suspended Op 6 after the provider has conclusively observed
    /// compute absence. Keep the receipt and retained-home state on the same
    /// parent write as the lifecycle event and metering.
    pub(crate) async fn publish_retained_pause(
        &self,
        ctx: &OperationContext,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::lifecycle_execution::{load_sandbox_agents, LifecycleLoadError};
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer2_core::sandbox::AgentStatus;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(Confirmed::Superseded);
        }
        let replay = retained_publication_filter(
            ctx,
            SandboxStatus::Paused,
            doc! { "op_pause_receipt_sha256": proof_sha256 },
        )?;
        let phases = self.sandbox_phases(SandboxStatus::Pausing.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            match check_fence(&self.sandboxes, &mut session, ctx.resource_id(), ctx.lease.op_fence)
                .await.map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let predicate = sandbox_phase_filter(
                SandboxStatus::Pausing.as_str(), ctx, OpExecPhase::Executing, true,
            ).map_err(ApplyError::Domain)?;
            let Some(row) = self.sandboxes.find_one(predicate).session(&mut session)
                .await.map_err(ApplyError::Driver)? else {
                return if self.sandboxes.find_one(replay).projection(doc! {"_id": 1})
                    .session(&mut session).await.map_err(ApplyError::Driver)?.is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let agents = load_sandbox_agents(self, &current.id, &mut session)
                .await.map_err(|error| match error {
                    LifecycleLoadError::Domain(error) => ApplyError::Domain(error),
                    LifecycleLoadError::Driver(error) => ApplyError::Driver(error),
                })?;
            if agents.iter().any(|agent| {
                agent.sandbox_id != current.id
                    || agent.owner != current.owner
                    || (agent.status.is_live() && agent.status != AgentStatus::Paused)
                    || agent.conversation.active_turn.is_some()
            }) {
                return Err(conflict());
            }
            let next = prepare(&current).map_err(ApplyError::Domain)?;
            let event = SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            };
            let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            fields.insert("op_pause_receipt_sha256", proof_sha256);
            let write = phases.prepare_phase_c(
                ctx,
                doc! {"$set": fields},
                doc! {
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                    "event": bson::serialize_to_bson(&event).map_err(|error| corrupt(error.to_string()))?,
                },
            ).map_err(ApplyError::Domain)?;
            let applied = phases.publish_terminal_in_session(&write, &mut session).await?;
            if !matches!(applied, Confirmed::Applied(())) {
                return Ok(applied);
            }
            crate::store::sandbox_usage::save::record_saved(
                self, &mut session, &next, current.revision,
            ).await?;
            crate::store::sandbox_events::append_in_transaction(
                self, &mut session, &next.id, next.updated_at, event,
            ).await?;
            terminal = Some(write);
            Ok(Confirmed::Applied(()))
        }.await;
        let write = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(write)) => write,
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Confirmed::Applied(())),
            CommitOutcome::Unknown(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(db_unavailable(error))
            }
        }
    }

    pub(crate) async fn publish_retained_revive(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        dispatch_sha256: &str,
        receipt_sha256: &str,
        credential: Option<(
            &crate::store::MongoSandboxCredentialStore,
            &layer2_core::sandbox::SandboxCredentialAuthority,
        )>,
        verify: impl FnOnce(
            CurrentRevivePublication,
        ) -> Result<
            (
                layer2_core::sandbox::store::SandboxLifecycleMutation,
                Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>,
            ),
            SandboxStoreError,
        >,
    ) -> Result<crate::sandbox::worker::fenced_timeout::Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        use crate::store::agent_log_segments::read_format;
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::agents::read_agent;
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(Confirmed::Superseded);
        }
        let replay = retained_publication_filter(
            ctx,
            SandboxStatus::Active,
            doc! {
                "op_revive_dispatch.payload_sha256": dispatch_sha256,
                "op_revive_receipt_sha256": receipt_sha256,
            },
        )?;
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(db_unavailable)?;
        let phases = self.sandbox_phases(SandboxStatus::Reviving.as_str());
        let mut terminal = None;
        let staged = async {
            let id = ctx.resource_id();
            match self.retained_publication_fence(&mut scope, ctx).await? {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }

            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert(
                "$and",
                [doc! {
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                }],
            );
            let current_row = scope
                .find_one(&self.sandboxes, predicate.clone())
                .await
                .map_err(ApplyError::Driver)?;
            let Some(row) = current_row else {
                return if scope
                    .find_projected(&self.sandboxes, replay.clone(), doc! {"_id": 1})
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let (current, dispatch) =
                read_revive_authority(&row, ctx.runtime_generation, dispatch_sha256)?;
            let rows = self
                .retained_agents_in_scope(&mut scope, doc! {"sandbox_id": id, "status": "paused"})
                .await?;
            let agents = rows
                .iter()
                .map(read_agent)
                .collect::<Result<Vec<_>, _>>()
                .map_err(ApplyError::Domain)?;
            if agents
                .iter()
                .any(|agent| agent.sandbox_id != current.id || agent.owner != current.owner)
            {
                return Err(corrupt("retained reopen Agent lineage changed".into()));
            }
            let (mutation, tombstones) = verify(CurrentRevivePublication {
                lease: bson::deserialize_from_document(
                    row.get_document("op_lease")
                        .map_err(|error| corrupt(error.to_string()))?
                        .clone(),
                )
                .map_err(|error| corrupt(error.to_string()))?,
                sandbox: current.clone(),
                agents: agents.clone(),
                credential_renewal: ReviveCredentialRenewal::admitted(&row, &current)?,
                runtime: layer3_adapter::RuntimeHandle::new(dispatch.runtime_id),
                receiver: layer3_adapter::wire::v4::RuntimeIdentity {
                    sandbox_id: id.to_owned(),
                    generation: ctx.runtime_generation,
                    home_identity: dispatch.home_identity,
                    boot_id: dispatch.boot_id,
                },
            })
            .map_err(ApplyError::Domain)?;
            let mut legacy = Vec::new();
            for change in &mutation.agents {
                let (row, agent) = rows
                    .iter()
                    .zip(&agents)
                    .find(|(_, agent)| agent.id == change.agent.id)
                    .ok_or_else(conflict)?;
                if read_format(row).map_err(ApplyError::Domain)?.is_some() {
                    self.publish_retained_agent_in_scope(
                        &mut scope,
                        &ctx.lease,
                        agent,
                        change,
                        &mutation.appended_at,
                        true,
                    )
                    .await?;
                } else {
                    legacy.push((row, agent, change));
                }
            }

            let session = scope.release();
            match check_fence(&self.sandboxes, session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Err(conflict()),
                FenceCheck::Superseded => return Err(conflict()),
            }
            if let Some((custody, authority)) = credential {
                let material = custody.get_in_session(&current.id, authority.generation, session)
                    .await
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
                    .ok_or_else(conflict)?;
                if material.sandbox_id != current.id
                    || material.owner != current.owner
                    || material.source != current.credential.source
                    || material.authority != *authority
                    || !material.matches_source()
                    || !material.matches_connection(&current)
                    || mutation.sandbox.credential.current.as_ref() != Some(authority)
                {
                    return Err(conflict());
                }
            }
            let next = &mutation.sandbox;
            let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
            fields.insert("op_revive_receipt_sha256", receipt_sha256);
            let outcomes = mutation
                .agents
                .iter()
                .map(|change| (&change.agent, change.expected_revision, &change.logs))
                .collect::<Vec<_>>();
            let encode = |error: bson::error::Error| corrupt(error.to_string());
            let write = phases.prepare_phase_c(
                ctx,
                doc! {"$set": fields},
                doc! {
                    "dispatch_sha256": dispatch_sha256,
                    "receipt_sha256": receipt_sha256,
                    "agents": bson::serialize_to_bson(&outcomes).map_err(encode)?,
                    "tombstones": bson::serialize_to_bson(&tombstones).map_err(encode)?,
                    "events": bson::serialize_to_bson(&mutation.events).map_err(encode)?,
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let published = phases
                .publish_terminal_in_session(&write, session)
                .await?;
            if published != Confirmed::Applied(()) {
                return Ok(published);
            }
            for (row, agent, change) in legacy {
                self.publish_legacy_retained_agent(session, row, agent, change, &mutation.appended_at)
                    .await?;
            }
            self.clear_retained_reopen_tombstones(session, next, ctx.lease.op_fence, &tombstones)
                .await?;
            self.settle_published_revive_commands(session, ctx, &mutation)
                .await?;
            crate::store::sandbox_usage::save::record_saved(self, session, next, current.revision)
                .await?;
            for event in mutation.events {
                crate::store::sandbox_events::append_in_transaction(
                    self,
                    session,
                    &next.id,
                    mutation.appended_at.clone(),
                    event,
                )
                .await?;
            }
            let ready_count = mutation.agents.iter().filter(|change| {
                change.agent.status == layer2_core::sandbox::AgentStatus::Ready
            }).count();
            terminal = Some((write, ready_count, mutation.agents.len(), tombstones.len()));
            Ok(Confirmed::Applied(()))
        }.await;
        let (write, ready_count, requested_count, tombstone_count) = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(result)) => result,
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        let result = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Confirmed::Applied(()),
            CommitOutcome::Unknown(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await?
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                return Err(db_unavailable(error));
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        self.sandbox_admitted.notify_one();
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation = ctx.runtime_generation,
            ready_count,
            failed_count = requested_count - ready_count,
            tombstone_count,
            receipt_sha256 = %receipt_sha256,
            "Revive publication confirmed"
        );
        Ok(result)
    }

    async fn retained_agents_in_scope(
        &self,
        scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
        filter: Document,
    ) -> Result<Vec<Document>, ApplyError> {
        use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;

        let rows = scope
            .find_page(
                &self.agents,
                filter.clone(),
                doc! {"_id": 1},
                MAX_SANDBOX_LIFECYCLE_AGENTS as u32,
            )
            .await
            .map_err(ApplyError::Driver)?;
        if rows.len() < MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Ok(rows);
        }
        let last_id = rows[MAX_SANDBOX_LIFECYCLE_AGENTS - 1]
            .get_str("_id")
            .map_err(|error| corrupt(error.to_string()))?;
        let overflow = scope
            .find_projected(
                &self.agents,
                doc! {"$and": [filter, doc! {"_id": {"$gt": last_id}}]},
                doc! {"_id": 1},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if overflow.is_some() {
            return Err(corrupt(
                "too many Agents for a retained Sandbox operation".into(),
            ));
        }
        Ok(rows)
    }

    async fn publish_retained_agent_in_scope(
        &self,
        scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
        lease: &ActiveOpLease,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        at: &str,
        require_child_fence: bool,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log_integrity::{AppendCapacity, TransactionLogError};
        use crate::store::agent_log_segments::{
            publication::{request_digest, result_digest, PublicationIdentity},
            writer_commit::{publish_existing, AggregateUpdate, PublicationInput},
        };
        use crate::store::agents::{agent_replacement_fields, read_agent};
        use layer2_core::sandbox::AgentLogEntry;

        let row = scope
            .find_one(&self.agents, doc! { "_id": current.id.as_str() })
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        if read_agent(&row).map_err(ApplyError::Domain)? != *current
            || change.expected_revision != current.revision
        {
            return Err(conflict());
        }
        let child_fence = row
            .get_document("op_lease")
            .ok()
            .and_then(|lease| lease.get("op_fence"));
        if require_child_fence
            && child_fence
                .filter(|fence| {
                    matches!(fence,
                        Bson::Int32(value) if *value > 0
                    ) || matches!(fence, Bson::Int64(value) if *value > 0)
                })
                .is_none()
        {
            return Err(conflict());
        }
        let after = &change.agent;
        let logs = change
            .logs
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let seq = current
                    .conversation
                    .last_seq
                    .checked_add(index as u64 + 1)
                    .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
                Ok(AgentLogEntry {
                    agent_id: current.id.clone(),
                    seq,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                })
            })
            .collect::<Result<Vec<_>, ApplyError>>()?;
        let operation = PublicationIdentity {
            key: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("retained.publish_agent")
                .to_string(),
            fingerprint: request_digest(&(current, after, &logs)).map_err(ApplyError::Domain)?,
            appended_at: at.to_owned(),
        };
        let mut fields = agent_replacement_fields(after).map_err(ApplyError::Domain)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            &row,
            current,
            after,
            &mut fields,
        )
        .map_err(ApplyError::Domain)?;
        publish_existing(
            self,
            scope,
            PublicationInput {
                operation: &operation,
                current,
                next: after,
                logs: &logs,
                capacity: AppendCapacity::StopOrFailure,
                result_digest: result_digest(after).map_err(ApplyError::Domain)?,
            },
            AggregateUpdate {
                filter: doc! {
                    "_id": current.id.as_str(),
                    "sandbox_id": current.sandbox_id.as_str(),
                    "owner": current.owner.as_str(),
                    "revision": signed(current.revision, "Agent revision").map_err(corrupt)?,
                    "status": current.status.name(),
                    "op_lease.op_fence": child_fence.cloned().unwrap_or(Bson::Null),
                },
                fields,
            },
        )
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => ApplyError::Domain(error),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        })?;
        Ok(())
    }

    async fn publish_legacy_retained_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        at: &str,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log::scan_complete_log_with_session;
        use crate::store::agent_log_integrity::{
            audit_checkpoint, prepare_append, AppendCapacity, TransactionLogError,
        };
        use crate::store::agent_log_telemetry::ScanCaller;
        use crate::store::agents::{agent_replacement_fields, read_agent};
        use layer2_core::sandbox::AgentLogEntry;

        if read_agent(row).map_err(ApplyError::Domain)? != *current
            || change.expected_revision != current.revision
        {
            return Err(conflict());
        }
        let fence = row
            .get_document("op_lease")
            .ok()
            .and_then(|lease| lease.get("op_fence"))
            .and_then(|value| match value {
                Bson::Int32(fence) => u64::try_from(*fence).ok(),
                Bson::Int64(fence) => u64::try_from(*fence).ok(),
                _ => None,
            })
            .filter(|fence| *fence > 0)
            .ok_or_else(conflict)?;
        let map_log = |error| match error {
            TransactionLogError::Domain(error) => ApplyError::Domain(error),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        };
        let mut previous_logs = Vec::new();
        let summary = scan_complete_log_with_session(
            ScanCaller::CommandAdmission,
            self,
            &current.id,
            current.conversation.last_seq,
            session,
            |entry| {
                previous_logs.push(entry);
                Ok(())
            },
        )
        .await
        .map_err(map_log)?;
        let previous = audit_checkpoint(self, current, &previous_logs, session)
            .await
            .map_err(map_log)?;
        let next = &change.agent;
        let logs = change
            .logs
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let seq = current
                    .conversation
                    .last_seq
                    .checked_add(index as u64 + 1)
                    .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
                Ok(AgentLogEntry {
                    agent_id: current.id.clone(),
                    seq,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                })
            })
            .collect::<Result<Vec<_>, ApplyError>>()?;
        let semantic = previous
            .after_append(&logs, next)
            .map_err(ApplyError::Domain)?;
        let prepared = prepare_append(
            current,
            &summary,
            &logs,
            next.revision,
            semantic,
            AppendCapacity::StopOrFailure,
        )
        .map_err(ApplyError::Domain)?;
        let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            row,
            current,
            next,
            &mut fields,
        )
        .map_err(ApplyError::Domain)?;
        fields.insert("agent_log_integrity_v1", prepared.integrity);
        fields.insert(
            "last_seq",
            signed(next.conversation.last_seq, "Agent log cursor").map_err(corrupt)?,
        );
        let result = guarded_update!(
            &self.agents,
            session,
            current.id.as_str(),
            fence,
            current.status.name(),
            doc! {"$set": fields},
        )
        .await
        .map_err(guarded_error)?;
        if result != TransitionOutcome::Applied {
            return Err(conflict());
        }
        for entry in prepared.documents {
            self.agent_log
                .clone_with_type::<mongodb::bson::RawDocumentBuf>()
                .insert_one(entry)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
        }
        Ok(())
    }

    async fn settle_published_revive_commands(
        &self,
        session: &mut ClientSession,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_commands::binding::{CommandReviveOperation, ReviveSettlement};
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use layer2_core::sandbox::AgentStatus;

        for change in &mutation.agents {
            let child = &change.agent;
            let outcome = match child.status {
                AgentStatus::Ready => ReviveSettlement::Runnable,
                AgentStatus::Failed => ReviveSettlement::Failed(CommandFailure {
                    code: CommandFailureCode::AgentUnavailable,
                    at: mutation.appended_at.clone(),
                }),
                _ => return Err(conflict()),
            };
            self.settle_revive(
                session,
                CommandReviveOperation {
                    sandbox_id: &ctx.sandbox_id,
                    op_id: &ctx.lease.op_id,
                    op_fence: ctx.lease.op_fence,
                },
                &child.id,
                SandboxStatus::Active,
                outcome,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Domain(error) => {
                    ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
                }
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
        }
        Ok(())
    }

    /// Confirm the batch binding in Mongo before the worker sends it. A lost
    /// Mongo response yields a retry, which reuses the same durable dispatch.
    pub(crate) async fn confirm_revive_batch_dispatch(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        runtime: &layer3_adapter::RuntimeHandle,
        observed: &layer3_adapter::RuntimeStatus,
        payload_sha256: &str,
        tombstones: &[RetainedDirectoryTombstone],
    ) -> Result<crate::sandbox::worker::fenced_timeout::Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != observed.generation
            || observed.sandbox_id != sandbox.id.as_str()
        {
            return Ok(Confirmed::Superseded);
        }
        let dispatch = ReviveBatchDispatch {
            runtime_id: runtime.0.clone(),
            boot_id: observed.boot_id.clone(),
            home_identity: observed.home_identity.clone(),
            payload_sha256: payload_sha256.to_owned(),
            tombstones: tombstones.to_vec(),
        };
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .stage_revive_batch(&mut session, sandbox, ctx, &dispatch)
            .await;
        match staged {
            Ok(TransitionOutcome::Applied) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(())),
                CommitOutcome::Unknown(error) => {
                    let mut replay = sandbox_phase_filter(
                        SandboxStatus::Reviving.as_str(),
                        ctx,
                        OpExecPhase::Executing,
                        true,
                    )?;
                    replay.insert("$and", [executing_before_deadline()]);
                    replay.insert(
                        "op_revive_dispatch",
                        bson::serialize_to_bson(&dispatch)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    self.read_sandbox_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(()))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(unavailable)?;
                match outcome {
                    Ok(TransitionOutcome::StaleFence) => Ok(Confirmed::StaleFence),
                    Ok(TransitionOutcome::Superseded) => Ok(Confirmed::Superseded),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error)) => Err(unavailable(error)),
                    Ok(TransitionOutcome::Applied) => unreachable!("the staged success commits"),
                }
            }
        }
    }

    /// Record the exact runtime and batch before network dispatch. A caller may
    /// send the batch only after this transaction's write is confirmed and must
    /// abort the transaction on error.
    pub(in crate::store) async fn stage_revive_batch(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<TransitionOutcome, ApplyError> {
        use crate::store::work_schema::sandbox_phase_filter;

        let lease = &ctx.lease;
        let id = sandbox.id.as_str();
        match check_fence(&self.sandboxes, session, id, lease.op_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let generation = sandbox.lifecycle.runtime_generation_high_water;
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
            return Ok(TransitionOutcome::Superseded);
        };
        let valid_digest = |value: &str, length| {
            value.len() == length
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || sandbox.status.name() != SandboxStatus::Reviving.as_str()
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != generation
            || ctx.owner_epoch == 0
            || generation == 0
            || !valid_digest(&dispatch.boot_id, 32)
            || !valid_digest(&dispatch.payload_sha256, 64)
            || source.runtime_id != dispatch.runtime_id
            || source.boot_id.as_ref() == Some(&dispatch.boot_id)
            || sandbox
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != dispatch.home_identity)
        {
            return Ok(TransitionOutcome::Superseded);
        }
        let authority = sandbox_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )
        .map_err(ApplyError::Domain)?;
        let predicate = doc! { "$and": [
            authority,
            executing_before_deadline(),
            doc! {
                "owner": sandbox.owner.as_str(),
                "revision": signed(sandbox.revision, "Sandbox revision").map_err(corrupt)?,
                "runtime_image": &source.runtime_version,
            },
        ] };
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !retained_snapshot_matches(&row, sandbox)? {
            return Ok(TransitionOutcome::Superseded);
        }
        let serialized =
            bson::serialize_to_bson(dispatch).map_err(|error| corrupt(error.to_string()))?;
        if let Some(existing) = row.get("op_revive_dispatch") {
            return if existing == &serialized {
                Ok(TransitionOutcome::Applied)
            } else {
                Err(conflict())
            };
        }
        transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            lease.op_fence,
            SandboxStatus::Reviving.as_str(),
            predicate,
            doc! { "$set": { "op_revive_dispatch": serialized } },
        )
        .await
        .map_err(guarded_error)
    }

    /// Stage Op 6, its parked Agents, and the exact active-turn cutoffs in
    /// one transaction. The caller adds the control receipt or policy fence
    /// before committing and wakes the scheduler only after confirmation.
    pub(in crate::store) async fn stage_retained_pause_with_agents<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
        use crate::store::agent_log_segments::read_format;
        use crate::store::agents::read_agent;
        use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentStatus};

        let rows = self.retained_agents_in_scope(
            &mut scope,
            doc! {
                "sandbox_id": expected.id.as_str(),
                "status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused"]},
            },
        ).await?;
        let parent = scope
            .find_one(
                &self.sandboxes,
                doc! {"_id": expected.id.as_str(), "owner": expected.owner.as_str()},
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        if read_sandbox(&parent).map_err(ApplyError::Domain)? != *expected {
            return Err(conflict());
        }
        let lease = self
            .retained_successor(
                &parent,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let agent_sequence = rows
            .iter()
            .map(read_agent)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        if !matches!(request.cause, RetainedPauseCause::Manual)
            && agent_sequence.iter().any(|agent| {
                !matches!(agent.status, AgentStatus::Ready | AgentStatus::Paused)
                    || agent.conversation.active_turn.is_some()
                    || agent.work.step.is_pending()
                    || agent.requested_stop_reason.is_some()
                    || !agent.conversation.queued_messages.is_empty()
            })
        {
            return Err(conflict());
        }
        let mut changes = Vec::with_capacity(rows.len());
        for (row, previous) in rows.iter().zip(&agent_sequence) {
            if previous.sandbox_id != expected.id || previous.owner != expected.owner {
                return Err(corrupt(
                    "Pause Agent lineage differs from the parent".into(),
                ));
            }
            if previous.status == AgentStatus::Paused {
                if previous.conversation.active_turn.is_some() {
                    return Err(conflict());
                }
                continue;
            }
            let change = prepare_pause_agent(previous, request.at)?;
            let segmented = read_format(row).map_err(ApplyError::Domain)?.is_some();
            if segmented {
                self.publish_retained_agent_in_scope(
                    &mut scope, &lease, previous, &change, request.at, false,
                )
                .await?;
            }
            changes.push((row, previous, change, segmented));
        }

        let at = request.at;
        let session = scope.release();
        let parent = self
            .read_retained_admission(session, expected, AdmissionRequest::Pause)
            .await?;
        let pausing = self
            .stage_retained_pause_parent(session, expected, &parent, request, &lease)
            .await?;
        for (row, previous, change, segmented) in changes {
            let child_fence = self
                .fence_paused_agent(session, row, previous, &change, &lease, at, segmented)
                .await?;
            if let Some((index, kind)) = change
                .logs
                .iter()
                .enumerate()
                .find(|(_, kind)| matches!(kind, AgentLogKind::TurnInterrupted { .. }))
            {
                let cutoff = AgentLogEntry {
                    agent_id: previous.id.clone(),
                    seq: previous
                        .conversation
                        .last_seq
                        .checked_add(index as u64 + 1)
                        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                };
                self.settle_pause_turn(session, &lease, previous, child_fence, &cutoff)
                    .await
                    .map_err(command_apply_error)?;
            }
        }
        Ok((session, pausing, lease))
    }

    async fn fence_paused_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        previous: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        pause: &ActiveOpLease,
        at: &str,
        segmented: bool,
    ) -> Result<u64, ApplyError> {
        let prior = row
            .get("op_lease")
            .filter(|value| **value != Bson::Null)
            .map(|value| bson::deserialize_from_bson::<ActiveOpLease>(value.clone()))
            .transpose()
            .map_err(|error| corrupt(error.to_string()))?;
        let op = ActiveOpLease::successor(
            prior.as_ref(),
            pause.op_id.clone(),
            MajorOpKind::PauseSandbox,
            pause.owner_member.clone(),
            pause.deadline_at_ms - 30_000,
        )
        .ok_or_else(conflict)?;
        let child = previous.id.as_str();
        let lease = bson::serialize_to_document(&op).map_err(|error| corrupt(error.to_string()))?;
        let write = preempt_with_fence(&self.agents, session, child, lease, doc! {"$set": {}})
            .await
            .map_err(guarded_error)?;
        match write {
            PreemptionOutcome::Applied { fence } if fence == op.op_fence => {
                if !segmented {
                    let mut fenced = row.clone();
                    let mut current_lease = bson::serialize_to_document(&op)
                        .map_err(|error| corrupt(error.to_string()))?;
                    current_lease
                        .insert("op_fence", signed(fence, "Agent fence").map_err(corrupt)?);
                    fenced.insert("op_lease", current_lease);
                    self.publish_legacy_retained_agent(session, &fenced, previous, change, at)
                        .await?;
                }
                Ok(fence)
            }
            _ => Err(conflict()),
        }
    }

    /// Admit Op 7 alongside the caller's receipt, after its authorization and
    /// release checks. The caller owns the transaction and any post-commit wake.
    pub(in crate::store) async fn admit_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Revive)
            .await?;
        let image = expected
            .retained_runtime_binding()
            .map(|binding| binding.runtime_version.as_str())
            .ok_or_else(conflict)?;
        if !crate::agent_lifecycle::valid_immutable_image(image)
            || request.pending_followup_update.is_some_and(|target| {
                target == image || request.cause != SandboxReviveCause::ExplicitRequest
            })
        {
            return Err(conflict());
        }
        let saved_generation = match row.get("runtime_generation") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Int32(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(Bson::Int64(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(_) => return Err(corrupt("invalid Sandbox runtime generation".into())),
        };
        let generation = saved_generation
            .max(expected.lifecycle.runtime_generation_high_water)
            .checked_add(1)
            .ok_or_else(conflict)?;
        let mut next = expected.clone();
        next.begin_revive(request.cause, request.at.into())
            .map_err(|_| conflict())?;
        // The embedded aggregate still validates against the historical shape.
        // The Op 7 lease is the sole dispatcher authority for this admission.
        next.work.step = SandboxWorkStep::None;
        next.lifecycle.runtime_generation_high_water = generation;
        next.hydrate_pending_followup_update(request.pending_followup_update.map(str::to_owned))
            .map_err(|_| conflict())?;
        let mut fields = retained_operation_fields(&row, &next, request.owner_epoch)?;
        fields.insert(
            "runtime_generation",
            signed(generation, "runtime generation").map_err(corrupt)?,
        );
        fields.insert("runtime_image", image);
        if let Some(target) = next.pending_followup_update() {
            fields.insert("pending_followup_update", target);
        }
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::ReviveSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let renewal = ReviveCredentialRenewal::capture(&next, lease.deadline_at_ms)?;
        fields.insert(
            "op_revive_credential_renewal",
            bson::serialize_to_bson(&renewal).map_err(|error| corrupt(error.to_string()))?,
        );
        next.hydrate_operation_lease(Some(lease.clone()));
        self.stage_retained_operation(session, expected, &next, &lease, fields)
            .await?;
        self.fence_retained_agents_without_a_lease(session, &next, &lease)
            .await?;
        Ok((next, lease))
    }

    /// A retained Paused Agent may predate numbered operations. Give it an
    /// initial fence in the same admission as its parent's Op 7.
    async fn fence_retained_agents_without_a_lease(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;

        let mut cursor = self
            .agents
            .find(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "status": "paused",
                "op_lease": Bson::Null,
            })
            .projection(doc! {"_id": 1, "owner": 1})
            .limit(MAX_SANDBOX_LIFECYCLE_AGENTS as i64 + 1)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut agents = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(ApplyError::Driver)?;
            if row.get_str("owner").ok() != Some(sandbox.owner.as_str()) {
                return Err(conflict());
            }
            agents.push(
                row.get_str("_id")
                    .map_err(|error| corrupt(error.to_string()))?
                    .to_owned(),
            );
        }
        if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Err(corrupt("too many retained Agents for Op 7".into()));
        }
        if agents.is_empty() {
            return Ok(());
        }
        let duration_ms = i64::try_from(revive.op_kind.hard_deadline().as_millis())
            .map_err(|error| corrupt(error.to_string()))?;
        let admitted_at = revive
            .deadline_at_ms
            .checked_sub(duration_ms)
            .ok_or_else(conflict)?;
        let child = ActiveOpLease::successor(
            None,
            revive.op_id.clone(),
            revive.op_kind,
            revive.owner_member.clone(),
            admitted_at,
        )
        .ok_or_else(conflict)?;
        let lease =
            bson::serialize_to_document(&child).map_err(|error| corrupt(error.to_string()))?;
        for id in agents {
            let fenced =
                preempt_with_fence(&self.agents, session, &id, lease.clone(), doc! {"$set": {}})
                    .await
                    .map_err(guarded_error)?;
            if fenced
                != (PreemptionOutcome::Applied {
                    fence: child.op_fence,
                })
            {
                return Err(conflict());
            }
        }
        Ok(())
    }

    async fn read_retained_admission(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: AdmissionRequest<'_>,
    ) -> Result<Document, ApplyError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let status = row
            .get("status")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<SandboxStatus>(value).ok());
        if current != *expected
            || status.is_none_or(|status| {
                admit(AdmissionState::new(status), request) != AdmissionDecision::Admit
            })
            || row.contains_key("channel_reuse_cleanup_execution")
            || row
                .get("pending_followup_update")
                .is_some_and(|value| value != &Bson::Null)
        {
            return Err(conflict());
        }
        Ok(row)
    }

    async fn retained_successor(
        &self,
        row: &Document,
        kind: MajorOpKind,
        id: &str,
        member: &str,
    ) -> Result<ActiveOpLease, ApplyError> {
        let previous = match row.get("op_lease") {
            None | Some(Bson::Null) => None,
            Some(value) => Some(
                bson::deserialize_from_bson::<ActiveOpLease>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?,
            ),
        };
        let now = self
            .client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(ApplyError::Driver)?
            .get_datetime("localTime")
            .map_err(|error| corrupt(error.to_string()))?
            .timestamp_millis();
        ActiveOpLease::successor(previous.as_ref(), id.into(), kind, member.into(), now)
            .ok_or_else(conflict)
    }

    async fn stage_retained_operation(
        &self,
        session: &mut ClientSession,
        previous: &Sandbox,
        next: &Sandbox,
        lease: &ActiveOpLease,
        fields: Document,
    ) -> Result<(), ApplyError> {
        let lease_document =
            bson::serialize_to_document(lease).map_err(|error| corrupt(error.to_string()))?;
        match preempt_with_fence(
            &self.sandboxes,
            session,
            next.id.as_str(),
            lease_document,
            doc! {
                "$set": fields,
                "$unset": {
                    "op_retry_at_ms": "",
                    "op_rollback_cause": "",
                    "op_committed_phase": "",
                    "op_revive_dispatch": "",
                    "op_revive_receipt_sha256": "",
                    "op_revive_rollback_sha256": "",
                    "op_revive_rollback_suspend_permit": "",
                    "op_runtime_transition_permit": "",
                    "op_pause_receipt_sha256": "",
                },
            },
        )
        .await
        .map_err(guarded_error)?
        {
            PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {
                crate::store::sandbox_usage::save::record_saved(
                    self,
                    session,
                    next,
                    previous.revision,
                )
                .await?;
                crate::store::sandbox_events::append_in_transaction(
                    self,
                    session,
                    &next.id,
                    next.updated_at.clone(),
                    SandboxEventKind::StatusChanged {
                        from: previous.status,
                        to: next.status,
                    },
                )
                .await?;
                tracing::debug!(
                    sandbox_id = %next.id,
                    operation_id = %lease.op_id,
                    operation = ?lease.op_kind,
                    fence,
                    generation = next.lifecycle.runtime_generation_high_water,
                    "staged retained Sandbox operation"
                );
                Ok(())
            }
            PreemptionOutcome::Applied { .. } => Err(corrupt(
                "retained operation fence disagrees with admission".into(),
            )),
            PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => Err(conflict()),
        }
    }
}

fn prepare_pause_agent(
    current: &layer2_core::sandbox::Agent,
    at: &str,
) -> Result<layer2_core::sandbox::store::SandboxLifecycleAgentMutation, ApplyError> {
    use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, AgentWorkStep};

    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(agent.conversation.interrupt_active_turn());
    agent.conversation.turn_timeout = None;
    agent
        .transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| conflict())?;
    logs.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Paused,
    });
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(logs.len() as u64)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent.work.lease = None;
    agent.work.step = AgentWorkStep::None;
    agent.work.next_fence = agent.work.next_fence.checked_add(1).ok_or_else(conflict)?;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs,
    })
}

fn cancel_paused_agent(
    current: &Agent,
    generation: u64,
    at: &str,
) -> Result<layer2_core::sandbox::store::SandboxLifecycleAgentMutation, ApplyError> {
    use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
    use layer2_core::sandbox::{AgentLogKind, AgentStatus};

    if current.status != AgentStatus::Paused
        || current.conversation.runtime_generation != Some(generation)
        || current.conversation.active_turn.is_some()
        || current.conversation.turn_timeout.is_some()
    {
        return Err(conflict());
    }
    let mut agent = current.clone();
    agent
        .transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(|error| corrupt(error.to_string()))?;
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs: vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        }],
    })
}

fn command_apply_error(error: crate::store::agent_commands::ApplyError) -> ApplyError {
    match error {
        crate::store::agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
        }
        crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

fn read_revive_authority(
    row: &Document,
    generation: u64,
    payload_sha256: &str,
) -> Result<(Sandbox, ReviveBatchDispatch), ApplyError> {
    let dispatch: ReviveBatchDispatch = bson::deserialize_from_bson(
        row.get("op_revive_dispatch")
            .cloned()
            .ok_or_else(conflict)?,
    )
    .map_err(|error| corrupt(error.to_string()))?;
    let sandbox = read_sandbox(row).map_err(ApplyError::Domain)?;
    let source = sandbox
        .lifecycle
        .suspended_runtime
        .as_ref()
        .ok_or_else(conflict)?;
    if dispatch.payload_sha256 != payload_sha256
        || dispatch.runtime_id != source.runtime_id
        || source.boot_id.as_ref() == Some(&dispatch.boot_id)
        || sandbox.lifecycle.runtime_generation_high_water != generation
        || row.get_str("runtime_image").ok() != Some(source.runtime_version.as_str())
        || sandbox
            .retained_home_recovery()
            .is_none_or(|home| home.home_identity != dispatch.home_identity)
    {
        return Err(conflict());
    }
    Ok((sandbox, dispatch))
}

fn retained_operation_fields(
    row: &Document,
    next: &Sandbox,
    owner_epoch: u64,
) -> Result<Document, ApplyError> {
    let claim = next
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .and_then(|home| home.native_pool.as_ref())
        .filter(|native| !native.cleaned && native.cleanup.is_none())
        .and_then(|native| native.claim.as_ref())
        .ok_or_else(conflict)?;
    let shard_id = i32::from(layer2_core::sandbox_shard_id(next.id.as_str()));
    if row
        .get("shard_id")
        .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, i64::from(shard_id)))
    {
        return Err(corrupt("Sandbox shard disagrees with its identity".into()));
    }
    let epoch = signed(owner_epoch, "owner epoch").map_err(corrupt)?;
    if epoch == 0
        || row
            .get("owner_epoch")
            .is_some_and(|value| !numeric_matches(value, epoch))
    {
        return Err(conflict());
    }
    let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
    fields.insert("shard_id", shard_id);
    fields.insert("owner_epoch", epoch);
    fields.insert("op_attempt", 0_i64);
    // The retained claim remains the allocation authority until the worker
    // observes the exact controller belonging to the admitted operation.
    fields.insert(
        "op_quiescence_target",
        doc! {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    );
    Ok(fields)
}

fn numeric_matches(value: &Bson, expected: i64) -> bool {
    match value {
        Bson::Int32(value) => i64::from(*value) == expected,
        Bson::Int64(value) => *value == expected,
        _ => false,
    }
}

fn executing_before_deadline() -> Document {
    doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
}

fn retained_snapshot_matches(row: &Document, expected: &Sandbox) -> Result<bool, ApplyError> {
    let actual = read_sandbox(row).map_err(ApplyError::Domain)?;
    let mut expected = expected.clone();
    if let (Some(previous), Some(current)) = (
        expected.operation_lease().cloned(),
        actual.operation_lease(),
    ) {
        let mut renewed = previous.clone();
        renewed.lease_until_ms = current.lease_until_ms;
        if renewed == *current && previous.lease_until_ms <= current.lease_until_ms {
            expected.hydrate_operation_lease(Some(renewed));
        }
    }
    Ok(actual == expected)
}

fn retained_publication_filter(
    ctx: &OperationContext,
    status: SandboxStatus,
    receipt: Document,
) -> Result<Document, SandboxStoreError> {
    let mut filter = crate::store::work_schema::sandbox_phase_filter(
        status.as_str(),
        ctx,
        OpExecPhase::Executing,
        false,
    )?;
    filter.extend(receipt);
    Ok(filter)
}

fn db_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => db_unavailable(error),
    }
}

fn guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}
