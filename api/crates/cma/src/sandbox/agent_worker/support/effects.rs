use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use layer2_core::agent_ownership::{
    LifecycleLeaseClaim, LifecycleResource, ScopedCandidate, TrackedLifecycleLease, WorkScope,
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication, AgentStartupReady, SandboxStoreError,
};
#[cfg(test)]
use layer2_core::sandbox::store::{AgentWorkMutation, MAX_AGENT_CLEANUP_DEBT};
use layer2_core::sandbox::{Agent, AgentWorkStep};
#[cfg(test)]
use layer2_core::sandbox::{AgentCleanupDebt, ResolvedAgentSkill, Sandbox};
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    PreparedAgentResources, RuntimeIdentity, WorktreeTarget,
};
use layer3_adapter::{AdapterError, AgentHomeRequest, RuntimeHandle};

#[cfg(test)]
use super::claimed_fence;
use super::{lifecycle_failure::ScopedTimeout, RequestEvidence};
use crate::sandbox::agent_worker::{AgentWorker, ConnectionSweep, RegisteredAgentOperations};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceTarget,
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

pub(crate) struct AgentPurgePlan {
    pub(crate) authority_fence: u64,
    pub(crate) provenance: MutationProvenance,
}

#[derive(Debug)]
pub(crate) enum AgentOpenError {
    Effect(PhaseBError),
    Write(SandboxStoreError),
    StaleFence,
    Superseded,
}

impl From<PhaseBError> for AgentOpenError {
    fn from(error: PhaseBError) -> Self {
        Self::Effect(error)
    }
}

impl From<SandboxStoreError> for AgentOpenError {
    fn from(error: SandboxStoreError) -> Self {
        match error {
            SandboxStoreError::Unavailable(_) | SandboxStoreError::Conflict => {
                PhaseBError::RetryAfter(Duration::from_millis(250)).into()
            }
            _ => PhaseBError::Fatal.into(),
        }
    }
}

impl From<AdapterError> for AgentOpenError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::StaleFence { .. } => Self::StaleFence,
            AdapterError::AccessRevoked => Self::Superseded,
            AdapterError::Unavailable(_)
            | AdapterError::RuntimeLedgerHold(_)
            | AdapterError::RuntimeStartupHold(_)
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::AtCapacity(_) => {
                PhaseBError::RetryAfter(Duration::from_millis(250)).into()
            }
            _ => PhaseBError::Fatal.into(),
        }
    }
}

/// Only a reply that matches the admitted open can reach Ready publication.
#[derive(Debug)]
pub(crate) struct VerifiedAgentOpen(AgentStartupReady);

impl VerifiedAgentOpen {
    pub(crate) fn proof(&self) -> &AgentStartupReady {
        &self.0
    }
}

/// The control worker owns discovery and execution of the winning Stop,
/// Restart or Delete. Startup discovery and execution stay in AgentWorker.
#[async_trait::async_trait]
pub(crate) trait ScopedAgentControls: Send + Sync {
    async fn due_control_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError>;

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

    async fn run_control(&self, claim: &AgentOperationClaim) -> Result<Outcome, ExecError>;
}

#[async_trait::async_trait]
pub(crate) trait ScopedAgentConnections: Send + Sync {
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

    /// Attach the committed conversation and wake its original command.
    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError>;
}

pub(crate) struct ScopedAgentOperations {
    pub(crate) controls: Arc<dyn ScopedAgentControls>,
    pub(crate) connections: Arc<dyn ScopedAgentConnections>,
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
        worker: &AgentWorker,
        registered: &RegisteredAgentOperations,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Outcome, ExecError> {
        let context = &self.context;
        let operations = &registered.effects;
        let store = worker.dependencies.store.as_ref();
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
            match operations.controls.confirm_claim(self).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
            if !scope_is_current() {
                return Ok(Outcome::Superseded);
            }
            return operations.controls.run_control(self).await;
        }
        let startup = self
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Agent startup is missing its durable claim",
            ))?;
        let sampling_started = tokio::time::Instant::now();
        let sample_deadline = sampling_started + ActiveOpLease::LEASE_DURATION / 2;
        let lease_reader = ScopedTimeout {
            writes: &registered.startup_writes,
            claim: startup,
            scope_is_current,
        };
        let observe_custody = async {
            if context.lease.phase == OpExecPhase::FencingRollback {
                lease_reader.confirmed_rollback_lease(context).await
            } else {
                store.startup_custody(startup, None).await
            }
        };
        let Some(incumbent) = tokio::time::timeout_at(sample_deadline, observe_custody)
            .await
            .map_err(|_| SandboxStoreError::Unavailable("Agent custody read expired".into()))??
        else {
            return Ok(Outcome::StaleFence);
        };

        let clock_sample = tokio::time::Instant::now();
        let Some(server_now) = tokio::time::timeout_at(
            sample_deadline,
            registered.startup_writes.server_time_ms(startup),
        )
        .await
        .map_err(|_| SandboxStoreError::Unavailable("Agent clock read expired".into()))??
        else {
            return Ok(Outcome::StaleFence);
        };
        let clock = || {
            let elapsed = i64::try_from(clock_sample.elapsed().as_millis()).unwrap_or(i64::MAX);
            server_now.saturating_add(elapsed)
        };
        if clock() >= incumbent.lease_until_ms {
            return Ok(Outcome::StaleFence);
        }
        let coordinator = worker.config.ownership.as_ref().ok_or_else(|| {
            SandboxStoreError::Unavailable("Agent lifecycle ownership is unavailable".into())
        })?;
        let track = |lease| {
            coordinator.track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Agent,
                resource_id: context.resource_id().to_owned(),
                status: AgentStatus::Starting.as_str().to_owned(),
                lease,
            })
        };
        let Ok(executing_watch) = track(incumbent) else {
            return Ok(Outcome::StaleFence);
        };
        let rollback_watch = OnceLock::new();
        let stopped = OnceLock::new();
        let may_act = || {
            let tracked = rollback_watch.get().unwrap_or(&executing_watch);
            scope_is_current()
                && stopped.get().is_none()
                && tracked
                    .subscribe()
                    .borrow()
                    .as_ref()
                    .is_some_and(|claim| claim.lease.lease_until_ms > clock())
        };
        let persistence = ScopedTimeout {
            writes: &registered.startup_writes,
            claim: startup,
            scope_is_current: &may_act,
        };
        let timeout = FencedTimeoutGuard::new(&persistence, &clock);
        let published = OnceLock::new();
        let outcome = timeout.run(
            context,
            async {
                let stop = |result| {
                    let _ = stopped.set(result);
                    Err(PhaseBError::RetryAfter(Duration::ZERO))
                };
                let opened = tokio::select! {
                    biased;
                    () = wait_for_startup_custody_loss(&executing_watch, &clock) => {
                        return stop(Ok(Outcome::StaleFence));
                    }
                    opened = self.open(worker, &registered.codex_config, &persistence, &may_act) => opened,
                };
                match opened {
                    Ok(receipt) => Ok(receipt),
                    Err(AgentOpenError::Effect(error)) => Err(error),
                    Err(AgentOpenError::StaleFence) => stop(Ok(Outcome::StaleFence)),
                    Err(AgentOpenError::Superseded) => stop(Ok(Outcome::Superseded)),
                    Err(AgentOpenError::Write(error)) => stop(Err(error)),
                }
            },
            async |rollback| {
                if context.lease.phase == OpExecPhase::Executing {
                    let lease = tokio::time::timeout(
                        ActiveOpLease::LEASE_DURATION / 2,
                        lease_reader.confirmed_rollback_lease(rollback),
                    )
                    .await
                    .map_err(|_| SandboxStoreError::Unavailable("Agent rollback custody read expired".into()))??;
                    let Some(lease) = lease else {
                        let _ = stopped.set(Ok(Outcome::StaleFence));
                        return Ok(None);
                    };
                    let Ok(tracked) = track(lease) else {
                        let _ = stopped.set(Ok(Outcome::StaleFence));
                        return Ok(None);
                    };
                    let _ = rollback_watch.set(tracked);
                }
                let tracked = rollback_watch.get().unwrap_or(&executing_watch);
                let purged = tokio::select! {
                    biased;
                    () = wait_for_startup_custody_loss(tracked, &clock) => {
                        let _ = stopped.set(Ok(Outcome::StaleFence));
                        return Ok(None);
                    }
                    purged = self.purge(worker, &persistence, rollback) => purged?,
                };
                match purged {
                    None => Ok(None),
                    Some(Confirmed::Applied(proof) | Confirmed::Replayed(proof)) => Ok(Some(proof)),
                    Some(Confirmed::StaleFence) => {
                        let _ = stopped.set(Ok(Outcome::StaleFence));
                        Ok(None)
                    }
                    Some(Confirmed::Superseded) => {
                        let _ = stopped.set(Ok(Outcome::Superseded));
                        Ok(None)
                    }
                }
            },
            async |receipt: VerifiedAgentOpen| {
                if !may_act() {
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
                persistence.publish_failed(&rollback, proof, cause).await
            },
        )
        .await?;
        if let Some(result) = stopped.into_inner() {
            return result.map_err(ExecError::from);
        }
        if let Some(receipt) = published
            .get()
            .filter(|_| scope_is_current() && outcome == Outcome::Published)
        {
            operations
                .connections
                .attach_ready(self, receipt.proof())
                .await?;
        }
        Ok(outcome)
    }

    async fn open(
        &self,
        worker: &AgentWorker,
        config: &CodexConfig,
        persistence: &ScopedTimeout<'_>,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<VerifiedAgentOpen, AgentOpenError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            boot_id,
            ..
        } = &self.context.quiescence_target
        else {
            return Err(PhaseBError::Fatal.into());
        };
        let Some(material) = persistence.open_material().await? else {
            return Err(AgentOpenError::StaleFence);
        };
        if !scope_is_current() {
            return Err(AgentOpenError::Superseded);
        }
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let expected = self
            .expected_open_resources(key.as_str())
            .ok_or(PhaseBError::Fatal)?;
        let provenance = MutationProvenance {
            originating_fence: material.originating_fence,
            runtime: RuntimeIdentity {
                sandbox_id: self.context.sandbox_id.to_string(),
                generation: self.context.runtime_generation,
                home_identity: self.home_identity.clone(),
                boot_id: boot_id.clone(),
            },
            workspace_id: Some(self.workspace_id.to_string()),
        };
        if !self.matches_provenance(&provenance, *authority_fence) {
            return Err(PhaseBError::Fatal.into());
        }
        let startup = self.startup.as_deref().ok_or(AgentOpenError::Superseded)?;
        let conversation_generation = startup
            .agent
            .conversation
            .runtime_generation
            .unwrap_or_default()
            .checked_add(1)
            .ok_or(PhaseBError::Fatal)?;
        let payload = match material.payload {
            Some(payload) => payload,
            None => {
                use crate::sandbox::agent_skills::AgentSkillResolutionError;
                let resolver = &worker.dependencies.skills;
                let resolve_error = |error| match error {
                    AgentSkillResolutionError::Unavailable(_) => {
                        PhaseBError::RetryAfter(Duration::from_millis(250))
                    }
                    AgentSkillResolutionError::NotFound(_)
                    | AgentSkillResolutionError::Invalid(_) => PhaseBError::Fatal,
                };
                let resolved;
                let material = match startup.agent.work.resolved_skills.as_deref() {
                    Some(material) => material,
                    None => {
                        resolved = resolver
                            .resolve(&startup.sandbox, &startup.agent.profile.content.skills)
                            .await
                            .map_err(resolve_error)?;
                        &resolved
                    }
                };
                let skills = resolver.runtime_skills(material).map_err(resolve_error)?;
                let options = crate::sandbox::runtime_mapping::runtime_options(
                    &startup.agent,
                    &startup.sandbox,
                    &startup.worktree,
                );
                let home = AgentHomeRequest::new(
                    key.as_str(),
                    options,
                    &startup.agent.profile.content.system_prompt,
                    skills,
                );
                render_open_agent_plan(
                    &home,
                    self.worktree.clone(),
                    expected.base_commit.clone(),
                    config,
                )?
            }
        };
        if payload.rt_op_id != key.as_str()
            || payload.resources.agent_id.as_str() != slot
            || payload.resources.worktree != self.worktree
            || payload.resources.base != expected.base_commit
        {
            return Err(PhaseBError::Fatal.into());
        }
        match persistence
            .pin_open_payload(&self.context, &payload, &provenance)
            .await
            .map_err(|error| match error {
                SandboxStoreError::Conflict => error.into(),
                // Unknown publication requires durable readback before this
                // claim may retry or start rollback.
                error => AgentOpenError::Write(error),
            })? {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
            Confirmed::StaleFence => return Err(AgentOpenError::StaleFence),
            Confirmed::Superseded => return Err(AgentOpenError::Superseded),
        }
        let open_request_sha256 =
            layer2_core::profiles::content_digest(&payload).map_err(|_| PhaseBError::Fatal)?;
        let request = OpenAgentCompleteRequest::new_v4(*authority_fence, payload, provenance);
        let runtime = self.inspect_claimed_runtime(worker).await?;
        let custody = worker
            .dependencies
            .store
            .startup_custody(startup, None)
            .await
            .map_err(|_| PhaseBError::RetryAfter(Duration::from_millis(250)))?;
        if custody.is_none() {
            return Err(AgentOpenError::StaleFence);
        }
        if !scope_is_current() {
            return Err(AgentOpenError::Superseded);
        }
        let reply = worker
            .dependencies
            .adapter
            .open_agent_complete(&runtime, &request)
            .await?;
        self.verify_open_reply(
            reply,
            &expected,
            conversation_generation,
            &open_request_sha256,
        )
        .map_err(Into::into)
    }

    pub(super) async fn inspect_claimed_runtime(
        &self,
        worker: &AgentWorker,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let startup = self.startup.as_deref().ok_or(AdapterError::AccessRevoked)?;
        let (runtime, _) = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            worker.dependencies.adapter.as_ref(),
            &startup.sandbox,
            &worker.config.deployment_id,
        )
        .await?;
        Ok(runtime)
    }

    fn expected_open_resources(&self, effect_key: &str) -> Option<PreparedAgentResources> {
        let startup = self.startup.as_deref()?;
        let options = crate::sandbox::runtime_mapping::runtime_options(
            &startup.agent,
            &startup.sandbox,
            &startup.worktree,
        );
        Some(PreparedAgentResources {
            agent_id: options.slot,
            worktree_path: options.working_directory,
            branch: format!("cma/{}-{effect_key}", self.worktree.name),
            base_commit: startup.workspace.resolved_commit.clone()?,
            home: options.home_directory,
        })
    }

    pub(in crate::sandbox) fn verify_open_reply(
        &self,
        reply: OpenAgentCompleteResponse,
        expected: &PreparedAgentResources,
        conversation_generation: u64,
        open_request_sha256: &str,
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
        let conversation_id: &str = reply.receipt.conversation_id.0.as_ref();
        if reply.authority_fence != *authority_fence
            || reply.receipt.rt_op_id != key.as_str()
            || resources.agent_id.as_str() != slot
            || resources != expected
            || conversation_id.is_empty()
            || conversation_id.len() > 512
            || conversation_id.trim() != conversation_id
            || conversation_id.chars().any(char::is_control)
        {
            return Err(PhaseBError::Fatal);
        }
        Ok(VerifiedAgentOpen(AgentStartupReady {
            agent_id: AgentId(slot.clone()),
            effect_key: reply.receipt.rt_op_id,
            open_request_sha256: open_request_sha256.to_owned(),
            authority_fence: reply.authority_fence,
            runtime_generation: conversation_generation,
            conversation_id: conversation_id.to_string(),
            worktree_path: reply.receipt.resources.worktree_path,
            worktree_branch: reply.receipt.resources.branch,
            worktree_base_commit: reply.receipt.resources.base_commit,
        }))
    }

    pub(in crate::sandbox) fn matches_provenance(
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
            && self.context.keys()
                == DeterministicKeyTree::new(
                    self.context.resource_id(),
                    self.context.lease.op_id.as_str(),
                    provenance.originating_fence,
                )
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

async fn wait_for_startup_custody_loss(
    tracked: &TrackedLifecycleLease,
    clock: &(dyn Fn() -> i64 + Sync),
) {
    let mut watch = tracked.subscribe();
    loop {
        let Some(expires_at) = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms)
        else {
            return;
        };
        let remaining = expires_at.saturating_sub(clock());
        if remaining <= 0 {
            return;
        }
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining as u64)) => {}
        }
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
