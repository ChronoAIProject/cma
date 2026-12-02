use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use layer2_core::agent_ownership::{
    LifecycleLeaseClaim, LifecycleResource, ScopedCandidate, TrackedLifecycleLease, WorkScope,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication, AgentStartupReady, SandboxStoreError,
};
use layer2_core::sandbox::WorkspaceStatus;
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::{MutationProvenance, WorktreeTarget};

use crate::sandbox::agent_worker::{AgentWorker, ConnectionSweep, RegisteredAgentOperations};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceTarget,
};

mod open;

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
    pub(crate) open_payload_sha256: Option<String>,
}

#[derive(Debug)]
pub(crate) enum AgentOpenError {
    Effect(PhaseBError),
    StartupHold,
    Worktree(crate::store::startup_open::StartupWorktreeRefusal),
    Skill(crate::store::startup_open::StartupSkillFailure),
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
    pub(in crate::sandbox) fn from_startup(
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
            if context.lease.op_kind == MajorOpKind::StopAgent
                && !matches!(
                    store
                        .get_workspace(&self.workspace_id)
                        .await?
                        .map(|workspace| workspace.status),
                    Some(WorkspaceStatus::Ready | WorkspaceStatus::Removing)
                )
            {
                return Ok(Outcome::Superseded);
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
        let lease_reader = registered.startup_writes.scope(startup, scope_is_current);
        let observe_custody = async {
            if context.lease.phase == OpExecPhase::FencingRollback {
                lease_reader.confirmed_rollback_lease(context).await
            } else {
                // Confirm the live lease across the hard deadline so the timeout
                // guard can route expired execution into rollback.
                store.startup_recovery_custody(startup).await
            }
        };
        let Some(incumbent) = tokio::time::timeout_at(sample_deadline, observe_custody)
            .await
            .map_err(|_| SandboxStoreError::Unavailable("Agent custody read expired".into()))??
        else {
            if context.lease.phase == OpExecPhase::Executing
                && scope_is_current()
                && store
                    .reject_startup_lineage(startup, scope_is_current)
                    .await?
            {
                return Ok(Outcome::Published);
            }
            return Ok(Outcome::StaleFence);
        };

        let clock_sample = tokio::time::Instant::now();
        let Some(server_now) =
            tokio::time::timeout_at(sample_deadline, lease_reader.server_time_ms())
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
        let persistence = registered.startup_writes.scope(startup, &may_act);
        use crate::store::startup_open::StartupRollbackProof;
        let timeout = FencedTimeoutGuard::new(persistence.as_ref(), &clock);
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
                    opened = self.open(worker, &registered.codex_config, persistence.as_ref(), &may_act) => opened,
                };
                match opened {
                    Ok(receipt) => Ok(receipt),
                    Err(AgentOpenError::Effect(error)) => Err(error),
                    Err(AgentOpenError::Skill(failure)) => {
                        persistence.observe_startup_skill_failure(failure);
                        Err(PhaseBError::Fatal)
                    }
                    Err(AgentOpenError::Worktree(refusal)) => {
                        persistence.observe_worktree_refusal(refusal);
                        Err(PhaseBError::Fatal)
                    }
                    Err(AgentOpenError::StartupHold) => {
                        use layer2_core::sandbox::store::{
                            AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
                        };
                        let failure = super::WorkerFailure::retryable(
                            AGENT_RUNTIME_STARTUP_HOLD,
                            AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
                        );
                        let delay = worker.failure_retry_delay(&startup.agent, &failure);
                        persistence.observe_startup_hold(clock().saturating_add(
                            i64::try_from(delay.as_millis()).unwrap_or(i64::MAX),
                        ));
                        Err(PhaseBError::RetryAfter(delay))
                    }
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
                if let Some(refusal) = persistence.read_worktree_refusal(rollback).await? {
                    return Ok(Some(StartupRollbackProof::Worktree(refusal)));
                }
                let tracked = rollback_watch.get().unwrap_or(&executing_watch);
                let purged = tokio::select! {
                    biased;
                    () = wait_for_startup_custody_loss(tracked, &clock) => {
                        let _ = stopped.set(Ok(Outcome::StaleFence));
                        return Ok(None);
                    }
                    purged = self.purge(worker, persistence.as_ref(), rollback, &may_act) => purged?,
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
                let publication_started = tokio::time::Instant::now();
                let publication = store
                    .publish_startup_ready(startup, receipt.proof(), &rfc3339_at(SystemTime::now()))
                    .await?;
                let confirmed = match publication {
                    AgentStartupPublication::Committed => {
                        worker.startup_ready_committed(startup, publication_started);
                        Confirmed::Applied(())
                    }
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
        if let Some(result) = stopped.get().cloned() {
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
