use std::{
    collections::BTreeSet,
    sync::OnceLock,
    time::{Duration, SystemTime},
};

use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentLifecycleStore, AgentStartupClaim, AgentStartupPublication, AgentStartupReady,
    SandboxStoreError,
};
#[cfg(test)]
use layer2_core::sandbox::store::{AgentWorkMutation, MAX_AGENT_CLEANUP_DEBT};
use layer2_core::sandbox::{Agent, AgentWorkStep};
#[cfg(test)]
use layer2_core::sandbox::{AgentCleanupDebt, ResolvedAgentSkill, Sandbox};
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
    OpenAgentCompleteRequest, OpenAgentCompleteResponse, PurgeAgentSlotRequest,
    PurgeAgentSlotResponse, WorktreeTarget,
};

#[cfg(test)]
use super::claimed_fence;
use super::{lifecycle_failure::ScopedTimeout, RequestEvidence};
#[cfg(test)]
use crate::sandbox::agent_worker::AgentWorker;
use crate::sandbox::agent_worker::ConnectionSweep;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceProof, QuiescenceTarget, RollbackCause, TimeoutPersistence,
};

pub(crate) struct AgentOperationClaim {
    pub(crate) startup: Option<Box<AgentStartupClaim>>,
    pub(crate) context: OperationContext,
    pub(crate) status: AgentStatus,
    pub(crate) owner: SubjectId,
    pub(crate) workspace_id: WorkspaceId,
    pub(crate) worktree_id: WorktreeId,
    pub(crate) worktree: WorktreeTarget,
    pub(crate) home_identity: String,
}

pub(crate) struct AgentOpenPlan {
    pub(crate) provenance: MutationProvenance,
    pub(crate) resources: AgentResourcePlan,
    pub(crate) launch: AgentProcessPlan,
}

pub(crate) struct AgentPurgePlan {
    pub(crate) authority_fence: u64,
    pub(crate) provenance: MutationProvenance,
}

/// Only a reply that matches the admitted open can reach Ready publication.
#[derive(Debug)]
pub(crate) struct VerifiedAgentOpen(AgentStartupReady);

impl VerifiedAgentOpen {
    pub(crate) fn proof(&self) -> &AgentStartupReady {
        &self.0
    }
}

/// The durable store owns guarded writes. The receiver operations use the
/// authenticated target in the claim and run outside MongoDB transactions.
#[async_trait::async_trait]
pub(crate) trait ScopedAgentOperations: TimeoutPersistence {
    async fn due_control_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError>;

    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError>;

    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError>;

    async fn claim_control_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        workspace_wait_revision: Option<u64>,
    ) -> Result<Option<AgentOperationClaim>, SandboxStoreError>;

    async fn confirm_claim(
        &self,
        claim: &AgentOperationClaim,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn server_time_ms(&self) -> Result<i64, SandboxStoreError>;

    /// Resolve the immutable request under the current startup fence.
    async fn open_plan(&self, claim: &AgentOperationClaim) -> Result<AgentOpenPlan, PhaseBError>;

    async fn open_complete(
        &self,
        claim: &AgentOperationClaim,
        request: OpenAgentCompleteRequest,
    ) -> Result<OpenAgentCompleteResponse, PhaseBError>;

    /// After R1, confirm current custody and reserve newer receiver authority.
    async fn purge_plan(
        &self,
        claim: &AgentOperationClaim,
        rollback: &OperationContext,
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError>;

    /// Return a receipt only after the authenticated receiver has fenced the
    /// slot, removed its resources and verified zero surviving processes.
    async fn purge_slot(
        &self,
        claim: &AgentOperationClaim,
        request: PurgeAgentSlotRequest,
    ) -> Result<Option<PurgeAgentSlotResponse>, SandboxStoreError>;

    /// Attach the committed conversation and wake its original command.
    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError>;

    async fn publish_failed(
        &self,
        claim: &AgentOperationClaim,
        rollback: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError>;

    async fn run_control(&self, claim: &AgentOperationClaim) -> Result<Outcome, ExecError>;
}

impl AgentOperationClaim {
    pub(in crate::sandbox::agent_worker) fn from_startup(
        startup: AgentStartupClaim,
    ) -> Result<Self, SandboxStoreError> {
        const INVALID_TARGET: SandboxStoreError =
            SandboxStoreError::InvalidTransaction("Agent startup has no exact runtime target");
        let runtime = startup.sandbox.runtime.as_ref().ok_or(INVALID_TARGET)?;
        let runtime_generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or(INVALID_TARGET)?;
        let boot_id = runtime
            .boot_id
            .as_ref()
            .filter(|boot| !boot.is_empty())
            .ok_or(INVALID_TARGET)?;
        let home_identity = startup
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(INVALID_TARGET)?
            .identity()
            .map_err(|_| INVALID_TARGET)?;
        let owner_epoch = startup.receiver_epoch.ok_or(INVALID_TARGET)?;
        let context = OperationContext {
            sandbox_id: startup.sandbox.id.clone(),
            resource: OperationResource::Agent(startup.agent.id.to_string()),
            lease: startup.lease.clone(),
            owner_epoch,
            runtime_generation,
            attempt: startup.agent.work.attempts,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: runtime.runtime_id.clone(),
                boot_id: boot_id.clone(),
                slot: startup.agent.id.to_string(),
                authority_fence: startup.lease.op_fence,
            },
        };
        Ok(Self {
            context,
            status: AgentStatus::Starting,
            owner: startup.agent.owner.clone(),
            workspace_id: startup.workspace.id.clone(),
            worktree_id: startup.worktree.id.clone(),
            worktree: WorktreeTarget {
                workspace: startup.workspace.name.clone(),
                name: startup.worktree.name.clone(),
            },
            home_identity,
            startup: Some(Box::new(startup)),
        })
    }

    pub(in crate::sandbox::agent_worker) async fn execute(
        &self,
        store: &dyn AgentLifecycleStore,
        operations: &dyn ScopedAgentOperations,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Outcome, ExecError> {
        let context = &self.context;
        match (context.lease.op_kind, self.status) {
            (MajorOpKind::StartAgent, AgentStatus::Starting)
            | (MajorOpKind::StopAgent, AgentStatus::Stopping)
            | (MajorOpKind::RestartAgent, AgentStatus::Restarting)
            | (MajorOpKind::DeleteAgent, AgentStatus::Deleting) => {}
            _ => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Agent status does not match its admitted operation",
                )
                .into());
            }
        }
        if !scope_is_current() {
            return Ok(Outcome::Superseded);
        }
        if context.lease.op_kind != MajorOpKind::StartAgent {
            match operations.confirm_claim(self).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
            if !scope_is_current() {
                return Ok(Outcome::Superseded);
            }
            return operations.run_control(self).await;
        }
        let startup = self
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Agent startup is missing its durable claim",
            ))?;
        if store.startup_custody(startup, None).await?.is_none() {
            return Ok(Outcome::StaleFence);
        }

        let server_now = operations.server_time_ms().await?;
        let started = tokio::time::Instant::now();
        let clock = || {
            let elapsed = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
            server_now.saturating_add(elapsed)
        };
        let persistence = ScopedTimeout {
            operations,
            scope_is_current,
        };
        let timeout = FencedTimeoutGuard::new(&persistence, &clock);
        let published = OnceLock::new();
        let run = timeout.run(
            context,
            self.open(operations, scope_is_current),
            async |rollback| self.purge(operations, rollback, scope_is_current).await,
            async |receipt: VerifiedAgentOpen| {
                if !scope_is_current() {
                    return Ok(Confirmed::Superseded);
                }
                tracing::debug!(
                    action_key = %receipt.proof().effect_key,
                    authority_fence = receipt.proof().authority_fence,
                    write_fence = context.lease.op_fence,
                    "Agent open receipt verified"
                );
                let publication = store
                    .publish_startup_ready(startup, receipt.proof(), &rfc3339_at(SystemTime::now()))
                    .await?;
                let confirmed = match publication {
                    AgentStartupPublication::Committed => Confirmed::Applied(()),
                    AgentStartupPublication::Replayed => Confirmed::Replayed(()),
                    AgentStartupPublication::StaleFence => return Ok(Confirmed::StaleFence),
                    AgentStartupPublication::Superseded => return Ok(Confirmed::Superseded),
                    AgentStartupPublication::KnownAborted | AgentStartupPublication::Unresolved => {
                        return Err(SandboxStoreError::Unavailable(
                            "Agent startup publication was not confirmed".into(),
                        ));
                    }
                };
                published.set(receipt).map_err(|_| {
                    SandboxStoreError::InvalidTransaction("Agent startup published twice")
                })?;
                Ok(confirmed)
            },
            async |proof, cause| {
                if !scope_is_current() {
                    return Ok(Confirmed::Superseded);
                }
                let mut rollback = context.clone();
                rollback.lease.phase = OpExecPhase::FencingRollback;
                operations
                    .publish_failed(self, &rollback, proof, cause)
                    .await
            },
        );
        tokio::pin!(run);
        let mut incumbent = context.lease.clone();
        let outcome = loop {
            tokio::select! {
                biased;
                result = &mut run => break result?,
                () = tokio::time::sleep(ActiveOpLease::LEASE_DURATION / 2) => {
                    if !scope_is_current() {
                        return Ok(Outcome::Superseded);
                    }
                    let Some(lease) = store.startup_custody(startup, Some(&incumbent)).await? else {
                        return Ok(Outcome::StaleFence);
                    };
                    incumbent = lease;
                }
            }
        };
        if let Some(receipt) = published.get().filter(|_| scope_is_current()) {
            operations.attach_ready(self, receipt.proof()).await?;
        }
        Ok(outcome)
    }

    async fn open(
        &self,
        operations: &dyn ScopedAgentOperations,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<VerifiedAgentOpen, PhaseBError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            ..
        } = &self.context.quiescence_target
        else {
            return Err(PhaseBError::Fatal);
        };
        let plan = operations.open_plan(self).await?;
        if !scope_is_current() {
            return Err(PhaseBError::RetryAfter(Duration::ZERO));
        }
        if !self.matches_provenance(&plan.provenance, *authority_fence)
            || plan.resources.agent_id.as_str() != slot
            || plan.resources.worktree != self.worktree
        {
            return Err(PhaseBError::Fatal);
        }
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let request = OpenAgentCompleteRequest::new_v4(
            *authority_fence,
            OpenAgentCompletePayload {
                rt_op_id: key.as_str().to_owned(),
                resources: plan.resources,
                launch: plan.launch,
            },
            plan.provenance,
        );
        let reply = operations.open_complete(self, request).await?;
        self.verify_open_reply(reply)
    }

    pub(in crate::sandbox) fn verify_open_reply(
        &self,
        reply: OpenAgentCompleteResponse,
    ) -> Result<VerifiedAgentOpen, PhaseBError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            ..
        } = &self.context.quiescence_target
        else {
            return Err(PhaseBError::Fatal);
        };
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let resources = &reply.receipt.resources;
        let conversation_id = &reply.receipt.conversation_id.0;
        if reply.authority_fence != *authority_fence
            || reply.receipt.rt_op_id != key.as_str()
            || resources.agent_id.as_str() != slot
            || resources.worktree_path.trim().is_empty()
            || resources.branch.trim().is_empty()
            || resources.base_commit.trim().is_empty()
            || resources.home.trim().is_empty()
            || conversation_id.trim().is_empty()
            || conversation_id.len() > 512
            || self.startup.as_ref().is_some_and(|startup| {
                resources.worktree_path != startup.worktree.path
                    || resources.branch != startup.worktree.branch
                    || startup.workspace.resolved_commit.as_ref() != Some(&resources.base_commit)
            })
        {
            return Err(PhaseBError::Fatal);
        }
        Ok(VerifiedAgentOpen(AgentStartupReady {
            agent_id: AgentId(slot.clone()),
            effect_key: reply.receipt.rt_op_id,
            authority_fence: reply.authority_fence,
            runtime_generation: self.context.runtime_generation,
            conversation_id: conversation_id.to_string(),
            worktree_path: reply.receipt.resources.worktree_path,
            worktree_branch: reply.receipt.resources.branch,
            worktree_base_commit: reply.receipt.resources.base_commit,
        }))
    }

    pub(super) fn matches_provenance(
        &self,
        provenance: &MutationProvenance,
        authority: u64,
    ) -> bool {
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return false;
        };
        provenance.runtime.sandbox_id == self.context.sandbox_id.as_str()
            && provenance.runtime.generation == self.context.runtime_generation
            && provenance.runtime.boot_id == *boot_id
            && provenance.workspace_id.as_deref() == Some(self.workspace_id.as_str())
            && !self.home_identity.is_empty()
            && provenance.runtime.home_identity == self.home_identity
            && provenance.originating_fence > 0
            && provenance.originating_fence <= authority
    }

    pub(in crate::sandbox::agent_worker) fn matches_candidate(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        owner_member: &str,
    ) -> bool {
        let context = &self.context;
        matches!(&context.resource, OperationResource::Agent(id) if id == candidate.id.as_str())
            && context.sandbox_id == candidate.sandbox_id
            && context.lease.owner_member == owner_member
            && !self.owner.as_str().is_empty()
            && !self.worktree_id.as_str().is_empty()
            && matches!(
                &context.quiescence_target,
                QuiescenceTarget::AgentSlot { slot, .. } if slot == candidate.id.as_str()
            )
    }
}

#[cfg(test)]
impl AgentWorker {
    pub(in crate::sandbox::agent_worker) async fn prepare_side_effect(
        &self,
        agent: Agent,
        evidence: &RequestEvidence,
        resolved_skills: Option<Vec<ResolvedAgentSkill>>,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<Agent, SandboxStoreError> {
        self.retry_startup_publication(agent, sandbox, now, |current, at| {
            self.prepare_side_effect_once(current, evidence, resolved_skills.clone(), at)
        })
        .await
    }

    async fn prepare_side_effect_once(
        &self,
        mut agent: Agent,
        evidence: &RequestEvidence,
        resolved_skills: Option<Vec<ResolvedAgentSkill>>,
        now: SystemTime,
    ) -> Result<Agent, SandboxStoreError> {
        if evidence.step != agent.work.step
            || (evidence.step == AgentWorkStep::MaterializeHome) != resolved_skills.is_some()
        {
            return Err(SandboxStoreError::Corrupt(
                "agent side-effect intent does not match its work step".into(),
            ));
        }
        if let Some(existing) = agent
            .work
            .cleanup_debt
            .iter()
            .find(|debt| debt.step == evidence.step)
        {
            return if existing.operation_id == evidence.operation_id
                && existing.request_sha256 == evidence.request_sha256
                && (resolved_skills.is_none() || agent.work.resolved_skills == resolved_skills)
            {
                Ok(agent)
            } else {
                Err(SandboxStoreError::Corrupt(
                    "agent side-effect intent changed across retry".into(),
                ))
            };
        }
        if agent.work.cleanup_debt.len() >= MAX_AGENT_CLEANUP_DEBT {
            return Err(SandboxStoreError::Corrupt(
                "agent side-effect intent capacity exceeded".into(),
            ));
        }
        let expected = agent.revision;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        if let Some(material) = resolved_skills {
            if agent.work.resolved_skills.is_some()
                && (agent.work.warm_conversation_id.is_none()
                    || agent.work.resolved_skills.as_ref() != Some(&material))
            {
                return Err(SandboxStoreError::Corrupt(
                    "agent skill selection has no home intent".into(),
                ));
            }
            agent.work.resolved_skills = Some(material);
        }
        agent.work.cleanup_debt.push(AgentCleanupDebt {
            step: evidence.step,
            operation_id: evidence.operation_id.clone(),
            request_sha256: evidence.request_sha256.clone(),
        });
        agent.updated_at = rfc3339_at(now);
        agent.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
        self.dependencies
            .store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: expected,
                holder: self.config.holder.clone(),
                fence,
                agent: agent.clone(),
                worktree: None,
                appended_at: rfc3339_at(now),
                sandbox_event: None,
                agent_logs: Vec::new(),
            })
            .await?;
        Ok(agent)
    }
}

pub(in crate::sandbox::agent_worker) fn settle_cleanup_debt(
    agent: &mut Agent,
    evidence: &RequestEvidence,
) -> Result<(), SandboxStoreError> {
    let Some(index) = agent
        .work
        .cleanup_debt
        .iter()
        .position(|debt| debt.step == evidence.step)
    else {
        return Ok(());
    };
    let debt = &agent.work.cleanup_debt[index];
    if debt.operation_id != evidence.operation_id || debt.request_sha256 != evidence.request_sha256
    {
        return Err(SandboxStoreError::Corrupt(
            "agent side-effect completion does not match its durable intent".into(),
        ));
    }
    agent.work.cleanup_debt.remove(index);
    Ok(())
}

pub(in crate::sandbox::agent_worker) fn settle_compensated_cleanup_debt(
    agent: &mut Agent,
    completed_step: AgentWorkStep,
) {
    let source_step = match completed_step {
        AgentWorkStep::CloseProcess | AgentWorkStep::EnsureProcessClosed => {
            AgentWorkStep::OpenConversation
        }
        AgentWorkStep::RemoveHome => AgentWorkStep::MaterializeHome,
        AgentWorkStep::RemoveWorktree => AgentWorkStep::AddWorktree,
        _ => return,
    };
    agent
        .work
        .cleanup_debt
        .retain(|debt| debt.step != source_step);
}
