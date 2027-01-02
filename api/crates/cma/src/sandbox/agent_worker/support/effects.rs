use cma_operation_runner::fenced_timeout::TimeoutCustodyRefresh;
use cma_operation_runner::{
    fenced_timeout::{
        phase_b_budget_ms,
        start_agent_rules::{
            agent_stop_workspace, agent_worker_route, startup_claim_candidate,
            startup_effect_scope, startup_effect_watch, startup_open_action,
            startup_purge_completion, startup_ready_effect, startup_receiver_owner_matches,
            startup_reconnect_conversation_matches, AgentWorkerRoute, StartupOpenAction,
            StartupOpenFailure, StartupPurgeCompletion, StartupReadyAction, StartupReadyEffect,
            StartupReadyEffects,
        },
    },
    ownership::OwnerIdentity,
};
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};
use tokio::time::{sleep, timeout, timeout_at, Instant};

use crate::sandbox::agent_worker::{
    startup_support::UPDATE_BUFFER, AgentWorker, ConnectionSweep, RegisteredAgentOperations,
};
use crate::sandbox::live_agents::{LiveAgentAttachment, LiveAgentRegistry};
use crate::sandbox::runtime_mapping::{runtime_capabilities, runtime_options};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceTarget,
};
use crate::store::agent_worker_transaction::startup_transaction::UNKNOWN_COMMIT;
use layer2_core::agent_ownership::{
    execution_authority, LifecycleLeaseClaim, LifecycleResource, ScopedCandidate,
    TrackedLifecycleLease, WorkScope,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::{rfc3339_at, AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use layer3_adapter::wire::v4::{MutationProvenance, WorktreeTarget};
use layer3_adapter::{AgentOpenRequest, ConversationId, RuntimeHandle};

mod open;

type StoreResult<T> = Result<T, SandboxStoreError>;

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
pub(crate) struct AgentOpenError(
    StartupOpenFailure<
        Duration,
        Instant,
        crate::store::startup_open::StartupSkillFailure,
        crate::store::startup_open::StartupWorktreeRefusal,
        SandboxStoreError,
    >,
);
/// Only a reply that matches the admitted open can reach Ready publication.
#[derive(Debug)]
pub(crate) struct VerifiedAgentOpen(AgentStartupReady);
impl VerifiedAgentOpen {
    pub(crate) fn proof(&self) -> &AgentStartupReady {
        &self.0
    }
}

/// Control worker owns Stop/Restart/Delete; startup stays in AgentWorker.
#[async_trait::async_trait]
pub(crate) trait ScopedAgentControls: Send + Sync {
    async fn due_control_in(
        &self,
        s: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        holds: &BTreeSet<AgentId>,
    ) -> StoreResult<Vec<ScopedCandidate<AgentId>>>;
    async fn claim_control_in(
        &self,
        s: &WorkScope<'_>,
        c: &ScopedCandidate<AgentId>,
        now: SystemTime,
        wait: Option<u64>,
    ) -> StoreResult<Option<AgentOperationClaim>>;
    async fn confirm_claim(&self, claim: &AgentOperationClaim) -> StoreResult<Confirmed<()>>;
    async fn run_control(&self, claim: &AgentOperationClaim) -> Result<Outcome, ExecError>;
}

#[async_trait::async_trait]
pub(crate) trait ScopedAgentConnections: Send + Sync {
    async fn reconcile_in(&self, s: &WorkScope<'_>, now: SystemTime) -> StoreResult<usize>;
    async fn reconcile_slice_in(
        &self,
        s: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> StoreResult<bool>;
    /// Attach the committed conversation and wake its original command.
    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> StoreResult<()>;
}

pub(crate) struct ScopedAgentOperations {
    pub(crate) controls: Arc<dyn ScopedAgentControls>,
    pub(crate) connections: Arc<dyn ScopedAgentConnections>,
}

impl AgentOperationClaim {
    pub(in crate::sandbox) fn from_startup(s: AgentStartupClaim) -> StoreResult<Self> {
        const ERR: SandboxStoreError =
            SandboxStoreError::InvalidTransaction("Agent startup has no exact runtime target");
        let rt = s.sandbox.runtime.as_ref().ok_or(ERR)?;
        let gen = rt.provision_generation.filter(|g| *g > 0).ok_or(ERR)?;
        let boot = rt.boot_id.as_ref().filter(|b| !b.is_empty()).ok_or(ERR)?;
        let lc = &s.sandbox.lifecycle;
        let home = lc.home.as_ref().and_then(|h| h.attachment()).ok_or(ERR)?;
        let (home_identity, owner_epoch) = (
            home.identity().map_err(|_| ERR)?,
            s.receiver_epoch.ok_or(ERR)?,
        );
        let slot = s.agent.id.to_string();
        let context = OperationContext {
            sandbox_id: s.sandbox.id.clone(),
            resource: OperationResource::Agent(slot.clone()),
            lease: s.lease.clone(),
            owner_epoch,
            runtime_generation: gen,
            attempt: s.agent.work.attempts,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: rt.runtime_id.clone(),
                boot_id: boot.clone(),
                slot,
                authority_fence: s.lease.op_fence,
            },
        };
        let worktree = WorktreeTarget {
            workspace: s.workspace.name.clone(),
            name: s.worktree.name.clone(),
        };
        Ok(Self {
            context,
            status: AgentStatus::Starting,
            owner: s.agent.owner.clone(),
            workspace_id: s.workspace.id.clone(),
            worktree_id: s.worktree.id.clone(),
            worktree,
            home_identity,
            startup: Some(Box::new(s)),
        })
    }

    // formal: blocked — Route the admitted Agent operation and require the parent Workspace for Stop. | Native worker and Store | Runner proves agent_worker_route and agent_stop_workspace. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
    pub(in crate::sandbox::agent_worker) async fn execute(
        &self,
        worker: &AgentWorker,
        registered: &RegisteredAgentOperations,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Outcome, ExecError> {
        let ctx = &self.context;
        let ops = &registered.effects;
        let store = worker.dependencies.store.as_ref();
        let Some(route) = agent_worker_route(ctx.lease.op_kind, self.status) else {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent status does not match its admitted operation",
            )
            .into());
        };
        if !scope_is_current() {
            return Ok(Outcome::Superseded);
        }
        if matches!(route, AgentWorkerRoute::Stop | AgentWorkerRoute::Control) {
            match ops.controls.confirm_claim(self).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
            if route == AgentWorkerRoute::Stop {
                let ws = store.get_workspace(&self.workspace_id).await?;
                if !agent_stop_workspace(ws.map(|workspace| workspace.status)) {
                    return Ok(Outcome::Superseded);
                }
            }
            return if scope_is_current() {
                ops.controls.run_control(self).await
            } else {
                Ok(Outcome::Superseded)
            };
        }
        let startup = self
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Agent startup is missing its durable claim",
            ))?;
        let unavail = |msg: &str| SandboxStoreError::Unavailable(msg.into());
        let deadline = Instant::now() + ActiveOpLease::LEASE_DURATION / 2;
        let lease_reader = registered.startup_writes.scope(startup, scope_is_current);
        let observe = async {
            if ctx.lease.phase == OpExecPhase::FencingRollback {
                lease_reader.confirmed_rollback_lease(ctx).await
            } else {
                store.startup_recovery_custody(startup).await.map(
                    cma_operation_runner::fenced_timeout::driver_rules::optional_timeout_refresh,
                )
            }
        };
        let incumbent = match timeout_at(deadline, observe)
            .await
            .map_err(|_| unavail("Agent custody read expired"))??
        {
            TimeoutCustodyRefresh::Current(incumbent) => incumbent,
            TimeoutCustodyRefresh::StaleFence => return Ok(Outcome::StaleFence),
            TimeoutCustodyRefresh::Missing if ctx.lease.phase == OpExecPhase::FencingRollback => {
                return Ok(Outcome::Superseded);
            }
            TimeoutCustodyRefresh::Missing => {
                let rejected = scope_is_current()
                    && store
                        .reject_startup_lineage(startup, scope_is_current)
                        .await?;
                return Ok(if rejected {
                    Outcome::Published
                } else {
                    Outcome::StaleFence
                });
            }
        };
        let Some(server_now) = timeout_at(deadline, lease_reader.server_time_ms())
            .await
            .map_err(|_| unavail("Agent clock read expired"))??
        else {
            return Ok(Outcome::StaleFence);
        };
        let clock_sample = Instant::now();
        let clock = || {
            let ms = i64::try_from(clock_sample.elapsed().as_millis()).unwrap_or(i64::MAX);
            server_now.saturating_add(ms)
        };
        if clock() >= incumbent.lease_until_ms {
            return Ok(Outcome::StaleFence);
        }
        let own = &worker.config.ownership;
        let coord = own
            .as_ref()
            .ok_or_else(|| unavail("Agent lifecycle ownership is unavailable"))?;
        let track = |lease| {
            coord.track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Agent,
                resource_id: ctx.resource_id().to_owned(),
                status: AgentStatus::Starting.as_str().to_owned(),
                lease,
            })
        };
        let Ok(executing_watch) = track(incumbent) else {
            return Ok(Outcome::StaleFence);
        };
        let (rollback_watch, stopped, published) =
            (OnceLock::new(), OnceLock::new(), OnceLock::new());
        let may_act = || {
            let sub = startup_effect_watch(&executing_watch, rollback_watch.get()).subscribe();
            let timing = sub
                .borrow()
                .as_ref()
                .map(|c| (clock(), c.lease.lease_until_ms));
            startup_effect_scope(scope_is_current(), stopped.get(), timing)
        };
        let persistence = registered.startup_writes.scope(startup, &may_act);
        use crate::store::startup_open::StartupRollbackProof;
        let guard = FencedTimeoutGuard::new(persistence.as_ref(), &clock);
        let outcome = guard
            .run(
                ctx,
                async {
                    let stop = |r| { let _ = stopped.set(r); Err(PhaseBError::CustodyLost) };
                    let opened = tokio::select! {
                        biased;
                        () = wait_for_startup_custody_loss(&executing_watch, &clock) => return stop(Ok(Outcome::StaleFence)),
                        r = self.open(worker, &registered.codex_config, persistence.as_ref(), &may_act) => r,
                    };
                    match startup_open_action(opened.map_err(|AgentOpenError(failure)| failure)) {
                        StartupOpenAction::Return(result) => result,
                        StartupOpenAction::RecordSkill(failure, error) => {
                            persistence.observe_startup_skill_failure(failure);
                            Err(error)
                        }
                        StartupOpenAction::RecordWorktree(refusal, error) => {
                            persistence.observe_worktree_refusal(refusal);
                            Err(error)
                        }
                        StartupOpenAction::RecordHold => {
                            use layer2_core::sandbox::store::{AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL};
                            let delay = worker.failure_retry_delay(&startup.agent, &super::WorkerFailure::retryable(AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL));
                            persistence.observe_startup_hold(clock().saturating_add(i64::try_from(delay.as_millis()).unwrap_or(i64::MAX)));
                            Err(PhaseBError::RetryAfter(delay))
                        }
                        StartupOpenAction::Stop(result, error) => {
                            let _ = stopped.set(result);
                            Err(error)
                        }
                    }
                },
                async |rollback| {
                    if ctx.lease.phase == OpExecPhase::Executing {
                        let lease = timeout(ActiveOpLease::LEASE_DURATION / 2, lease_reader.confirmed_rollback_lease(rollback))
                            .await.map_err(|_| unavail("Agent rollback custody read expired"))??;
                        let lease = match cma_operation_runner::fenced_timeout::driver_rules::typed_timeout_refresh(lease) {
                            Ok(lease) => lease,
                            Err(outcome) => {
                                let _ = stopped.set(Ok(outcome));
                                return Ok(None);
                            }
                        };
                        let Ok(tracked) = track(lease) else {
                            let _ = stopped.set(Ok(Outcome::StaleFence));
                            return Ok(None);
                        };
                        let _ = rollback_watch.set(tracked);
                    }
                    if let Some(r) = persistence.read_worktree_refusal(rollback).await? {
                        return Ok(Some(StartupRollbackProof::Worktree(r)));
                    }
                    let tracked = rollback_watch.get().unwrap_or(&executing_watch);
                    let purged = tokio::select! {
                        biased;
                        () = wait_for_startup_custody_loss(tracked, &clock) => { let _ = stopped.set(Ok(Outcome::StaleFence)); return Ok(None); }
                        r = self.purge(worker, persistence.as_ref(), rollback, &may_act) => r?,
                    };
                    match startup_purge_completion(purged) {
                        StartupPurgeCompletion::Awaiting => Ok(None),
                        StartupPurgeCompletion::Confirmed(proof) => Ok(Some(proof)),
                        StartupPurgeCompletion::Stop(outcome) => {
                            let _ = stopped.set(Ok(outcome));
                            Ok(None)
                        }
                    }
                },
                async |receipt: VerifiedAgentOpen| {
                    let confirmed = publish_startup_receipt(
                        worker, startup, receipt.proof(), ctx.lease.op_fence, &executing_watch, &clock, &may_act,
                    ).await?;
                    if matches!(confirmed, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                        published.set(receipt).map_err(|_| SandboxStoreError::InvalidTransaction("Agent startup published twice"))?;
                    }
                    Ok(confirmed)
                },
                async |proof, cause| {
                    if !scope_is_current() { return Ok(Confirmed::Superseded); }
                    let mut rollback = ctx.clone();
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
            ops.connections.attach_ready(self, receipt.proof()).await?;
        }
        Ok(outcome)
    }

    // formal: core — Qualify the discovered Agent using its exact claim and placements. | fenced_timeout::start_agent_rules::startup_claim_candidate
    pub(in crate::sandbox::agent_worker) fn matches_candidate(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        owner_member: &str,
        owner_epoch: u64,
    ) -> bool {
        startup_claim_candidate(
            &self.context,
            candidate.id.as_str(),
            &candidate.sandbox_id,
            owner_member,
            owner_epoch,
            self.owner.as_str(),
            self.worktree_id.as_str(),
        )
    }
}

// formal: blocked — Execute the Ready staging, custody, and publication steps selected by startup_ready_effect. | Runtime reconnect, registry activation and Store publication | The biased custody wait encloses staging. Activation follows either confirmed write result and only a new commit calls the completion observer. | sandbox::agent_worker_tests::staged_connection_tests::startup_custody_lost_during_receiver_staging_prevents_ready_publication
async fn publish_startup_receipt(
    worker: &AgentWorker,
    startup: &AgentStartupClaim,
    proof: &AgentStartupReady,
    write_fence: u64,
    executing_watch: &TrackedLifecycleLease,
    clock: &(dyn Fn() -> i64 + Sync),
    may_act: &(dyn Fn() -> bool + Sync),
) -> StoreResult<Confirmed<()>> {
    let before_staging = may_act();
    let mut staged = None;
    let mut after_staging = None;
    let mut publication = None;
    loop {
        let effect = startup_ready_effect(&StartupReadyEffects {
            before_staging,
            staged: staged.as_ref().map(Option::as_ref),
            after_staging,
            publication: publication
                .as_ref()
                .map(|(written, started)| (*written, started)),
        });
        match effect {
            StartupReadyEffect::StageReceiver => {
                tracing::debug!(action_key = %proof.effect_key, authority_fence = proof.authority_fence, write_fence, "Agent open receipt verified");
                let receiver = tokio::select! {
                    biased;
                    () = wait_for_startup_custody_loss(executing_watch, clock) => Ok(None),
                    receiver = stage_startup_receiver(worker, startup, proof) => receiver,
                }?;
                staged = Some(receiver);
            }
            StartupReadyEffect::CheckCustody => after_staging = Some(may_act()),
            StartupReadyEffect::PublishReady => {
                let publishing = Instant::now();
                let now = rfc3339_at(SystemTime::now());
                let written = worker
                    .dependencies
                    .store
                    .publish_startup_ready(startup, proof, &now)
                    .await?;
                publication = Some((written, publishing));
            }
            StartupReadyEffect::Commit(receiver, started) => {
                let started = *started;
                if receiver.is_some() {
                    let _ = staged.take().flatten().map(StagedReceiver::activate);
                }
                worker.startup_ready_committed(startup, started);
                return Ok(Confirmed::Applied(()));
            }
            StartupReadyEffect::Finish(action, receiver) => {
                if receiver.is_some() {
                    let _ = staged.take().flatten().map(StagedReceiver::activate);
                }
                return match action {
                    StartupReadyAction::ActivateAndNotify => Ok(Confirmed::Applied(())),
                    StartupReadyAction::ActivateReplay => Ok(Confirmed::Replayed(())),
                    StartupReadyAction::StaleFence => Ok(Confirmed::StaleFence),
                    StartupReadyAction::Superseded => Ok(Confirmed::Superseded),
                    StartupReadyAction::KnownAborted => Err(SandboxStoreError::Unavailable(
                        "Agent startup publication was aborted".into(),
                    )),
                    StartupReadyAction::Unresolved => {
                        Err(SandboxStoreError::Unavailable(UNKNOWN_COMMIT.into()))
                    }
                };
            }
        }
    }
}

struct StagedReceiver<'a>(&'a LiveAgentRegistry, Option<LiveAgentAttachment>);
impl StagedReceiver<'_> {
    fn activate(mut self) {
        let Some(a) = self.1.take() else { return };
        if self.0.publish_and_activate(&a).is_err() {
            self.0.rollback(&a);
        }
    }
}
impl Drop for StagedReceiver<'_> {
    fn drop(&mut self) {
        if let Some(a) = self.1.take() {
            self.0.rollback(&a);
        }
    }
}

// formal: blocked — Bind the Ready Agent, receiver epoch and returned conversation to the staged input. | Runtime reconnect and registry lock | Runner checks startup_receiver_owner_matches and startup_reconnect_conversation_matches at the existing live owner checks. | sandbox::agent_worker_tests::staged_connection_tests::initial_publication_uses_the_opened_stream_and_reconnects_after_loss
async fn stage_startup_receiver<'a>(
    worker: &'a AgentWorker,
    s: &AgentStartupClaim,
    p: &AgentStartupReady,
) -> StoreResult<Option<StagedReceiver<'a>>> {
    let Some(auth) = execution_authority().filter(|o| {
        startup_receiver_owner_matches(
            OwnerIdentity {
                agent_id: o.token.agent_id.as_str(),
                instance_id: &o.token.instance_id,
                epoch: o.token.epoch,
                protocol: o.token.protocol,
            },
            p.agent_id.as_str(),
            s.receiver_epoch,
        ) && o.is_current()
    }) else {
        return Ok(None);
    };
    let Some(rt_bind) = s.sandbox.runtime.as_ref() else {
        return Ok(None);
    };
    let Some(boot_id) = rt_bind.boot_id.as_ref().filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    let deps = &worker.dependencies;
    let caps = runtime_capabilities(deps.adapter.capabilities());
    caps.require(s.agent.capabilities.iter())
        .map_err(|missing| {
            SandboxStoreError::Unavailable(format!("Agent startup receiver lacks {missing:?}"))
        })?;
    let rt = RuntimeHandle(rt_bind.runtime_id.clone());
    let (cid, fence) = (&p.conversation_id, p.authority_fence);
    let opts = runtime_options(&s.agent, &s.sandbox, &s.worktree);
    let id = HostedAttachmentIdentity {
        runtime: rt.clone(),
        slot: opts.slot.clone(),
        authority_fence: fence,
        boot_id: boot_id.clone(),
        rt_op_id: p.effect_key.clone(),
        conversation_id: ConversationId::new(cid.as_str()),
        stream_id: None,
    };
    let req = AgentOpenRequest::new(&p.effect_key, opts, None);
    let reg = &deps.registry;
    let _lock = reg.lock_verified_attachment(&p.agent_id).await;
    if !auth.is_current() {
        return Ok(None);
    }
    let (tx, rx) = tokio::sync::mpsc::channel(UPDATE_BUFFER);
    let settings = super::super::startup_support::retained_attachment_settings(&s.agent);
    let recon = deps
        .adapter
        .reconnect_agent_with_prompt(&rt, fence, &req, settings, cid, None, tx);
    let fut = with_hosted_attachment_identity(id, recon);
    let ch = timeout(worker.config.open_timeout, fut)
        .await
        .map_err(|error| {
            SandboxStoreError::Unavailable(format!("Agent startup receiver reconnect: {error}"))
        })?
        .map_err(super::super::startup_support::attachment_refusal)?;
    if !startup_reconnect_conversation_matches(cid.as_str(), ch.conversation_id.as_deref())
        || !auth.is_current()
    {
        return Ok(None);
    }
    let att = reg
        .attach(
            p.agent_id.clone(),
            cid.clone(),
            p.runtime_generation,
            fence,
            s.agent.capabilities.clone(),
            ch.input,
            rx,
            deps.updates.clone(),
        )
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(Some(StagedReceiver(reg, Some(att))))
}

// formal: blocked — Wait until the tracked startup lease is withdrawn or its wall-clock budget closes. | Watch notification and Tokio timer | phase_b_budget_ms supplies the exact delay at each observation. | sandbox::agent_worker_tests::staged_connection_tests::startup_custody_lost_during_receiver_staging_prevents_ready_publication
async fn wait_for_startup_custody_loss(
    tracked: &TrackedLifecycleLease,
    clock: &(dyn Fn() -> i64 + Sync),
) {
    let mut watch = tracked.subscribe();
    loop {
        let remaining = watch
            .borrow_and_update()
            .as_ref()
            .and_then(|claim| phase_b_budget_ms(clock(), claim.lease.lease_until_ms));
        let Some(remaining) = remaining else { break };
        tokio::select! {
            changed = watch.changed() => { if changed.is_err() { break; } }
            () = sleep(Duration::from_millis(remaining)) => {}
        }
    }
}
