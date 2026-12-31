use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use cma_operation_runner::fenced_timeout::startup_open::{
    startup_open_action, StartupOpenAction, StartupOpenFailure,
};
use cma_operation_runner::fenced_timeout::{
    advance_wall_time_ms, phase_b_budget_ms, startup_active_watch, startup_attempt_completion,
    startup_custody_disposition,
    startup_custody_plan,
    startup_lineage_rejection_outcome, startup_purge_action,
    startup_ready_action, startup_ready_confirmation, startup_receipt_to_attach,
    startup_receipt_to_record, startup_rollback_watch,
    startup_watch_allows_effect, wall_budget_open,
    StartupAttemptCompletion, StartupCustodyDisposition, StartupCustodyRead, StartupPurgeAction,
    StartupReadyAction,
    StartupReadyRefusal,
};
use cma_operation_runner::receiver::{
    agent_candidate_claim_matches, agent_stop_workspace, agent_worker_route,
    startup_receiver_owner_matches, startup_reconnect_conversation_matches, startup_runtime_target,
    AgentWorkerRoute,
};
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
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupReady, SandboxStoreError,
};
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
pub(crate) struct AgentOpenError(StartupOpenFailure<
    Duration,
    Instant,
    crate::store::startup_open::StartupSkillFailure,
    crate::store::startup_open::StartupWorktreeRefusal,
    SandboxStoreError,
>);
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
    // formal: core — Use startup_runtime_target on the stored generation and boot before decoding Home and constructing the Agent slot. | receiver::startup_runtime_target
    pub(in crate::sandbox) fn from_startup(s: AgentStartupClaim) -> StoreResult<Self> {
        const ERR: SandboxStoreError =
            SandboxStoreError::InvalidTransaction("Agent startup has no exact runtime target");
        let rt = s.sandbox.runtime.as_ref().ok_or(ERR)?;
        let (gen, boot) =
            startup_runtime_target(rt.provision_generation, rt.boot_id.as_deref()).ok_or(ERR)?;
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
                boot_id: boot.to_owned(),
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

    // formal: blocked — Apply receiver::agent_worker_route, receiver::agent_stop_workspace and startup_custody_plan before dispatch. Apply fenced_timeout::startup_open::startup_open_action to the Open result inside FencedTimeoutGuard, then use startup_receipt_to_record before retaining Ready. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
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
        let phase = ctx.lease.phase;
        let custody_plan = startup_custody_plan(phase);
        let observe = async {
            match custody_plan.read {
                StartupCustodyRead::Recovery => store.startup_recovery_custody(startup).await,
                StartupCustodyRead::ConfirmedRollback => {
                    lease_reader.confirmed_rollback_lease(ctx).await
                }
            }
        };
        let observed = timeout_at(deadline, observe)
            .await
            .map_err(|_| unavail("Agent custody read expired"))??;
        let incumbent = match startup_custody_disposition(phase, observed) {
            StartupCustodyDisposition::Track(lease) => lease,
            StartupCustodyDisposition::CheckMissingLineage => {
                let rejected = scope_is_current()
                    && store.reject_startup_lineage(startup, scope_is_current).await?;
                return Ok(startup_lineage_rejection_outcome(rejected));
            }
            StartupCustodyDisposition::StaleFence => return Ok(Outcome::StaleFence),
        };
        let Some(server_now) = timeout_at(deadline, lease_reader.server_time_ms())
            .await
            .map_err(|_| unavail("Agent clock read expired"))??
        else {
            return Ok(Outcome::StaleFence);
        };
        let clock_sample = Instant::now();
        let clock = || advance_wall_time_ms(server_now, clock_sample.elapsed().as_millis());
        if !wall_budget_open(clock(), incumbent.lease_until_ms) {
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
            let watch = startup_active_watch(&executing_watch, rollback_watch.get());
            let sub = watch.subscribe();
            let live = sub
                .borrow()
                .as_ref()
                .is_some_and(|c| wall_budget_open(clock(), c.lease.lease_until_ms));
            scope_is_current() && startup_watch_allows_effect(stopped.get(), live)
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
                            persistence.observe_startup_hold(advance_wall_time_ms(clock(), delay.as_millis()));
                            Err(PhaseBError::RetryAfter(delay))
                        }
                        StartupOpenAction::Stop(result, error) => {
                            let _ = stopped.set(result);
                            Err(error)
                        }
                    }
                },
                async |rollback| {
                    if custody_plan.refresh_watch_on_rollback {
                        let lease = timeout(ActiveOpLease::LEASE_DURATION / 2, lease_reader.confirmed_rollback_lease(rollback))
                            .await.map_err(|_| unavail("Agent rollback custody read expired"))??;
                        let tracked = match startup_rollback_watch(lease.map(&track)) {
                            Ok(watch) => watch,
                            Err(outcome) => {
                                let _ = stopped.set(Ok(outcome));
                                return Ok(None);
                            }
                        };
                        let _ = rollback_watch.set(tracked);
                    }
                    if let Some(r) = persistence.read_worktree_refusal(rollback).await? {
                        return Ok(Some(StartupRollbackProof::Worktree(r)));
                    }
                    let tracked = startup_active_watch(&executing_watch, rollback_watch.get());
                    let purged = tokio::select! {
                        biased;
                        () = wait_for_startup_custody_loss(tracked, &clock) => { let _ = stopped.set(Ok(Outcome::StaleFence)); return Ok(None); }
                        r = self.purge(worker, persistence.as_ref(), rollback, &may_act) => r?,
                    };
                    match startup_purge_action(purged) {
                        StartupPurgeAction::WaitForProof => Ok(None),
                        StartupPurgeAction::UseProof(proof) => Ok(Some(proof)),
                        StartupPurgeAction::StaleFence => {
                            let _ = stopped.set(Ok(Outcome::StaleFence));
                            Ok(None)
                        }
                        StartupPurgeAction::Superseded => {
                            let _ = stopped.set(Ok(Outcome::Superseded));
                            Ok(None)
                        }
                    }
                },
                async |receipt: VerifiedAgentOpen| {
                    let confirmed = publish_startup_receipt(
                        worker, startup, receipt.proof(), ctx.lease.op_fence, &executing_watch, &clock, &may_act,
                    ).await?;
                    if let Some(receipt) = startup_receipt_to_record(receipt, confirmed) {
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
        let outcome = match startup_attempt_completion(stopped.get().cloned(), outcome) {
            StartupAttemptCompletion::Stopped(result) => return result.map_err(ExecError::from),
            StartupAttemptCompletion::Finish(outcome) => outcome,
        };
        if let Some(receipt) = published
            .get()
            .and_then(|receipt| startup_receipt_to_attach(receipt, scope_is_current(), outcome))
        {
            ops.connections.attach_ready(self, receipt.proof()).await?;
        }
        Ok(outcome)
    }

    // formal: core — Pass the exact borrowed claim, discovered coordinates and observed authority to the lineage rule. | receiver::agent_candidate_claim_matches
    pub(in crate::sandbox::agent_worker) fn matches_candidate(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        owner_member: &str,
        owner_epoch: u64,
    ) -> bool {
        agent_candidate_claim_matches(
            self.context.receiver_claim(),
            candidate.id.as_str(),
            candidate.sandbox_id.as_str(),
            owner_member,
            owner_epoch,
            self.owner.as_str(),
            self.worktree_id.as_str(),
        )
    }
}

// formal: blocked — Sample custody before staging and before the Store write. Apply startup_ready_action and startup_ready_confirmation to the exact Store result. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
async fn publish_startup_receipt(
    worker: &AgentWorker,
    startup: &AgentStartupClaim,
    proof: &AgentStartupReady,
    write_fence: u64,
    executing_watch: &TrackedLifecycleLease,
    clock: &(dyn Fn() -> i64 + Sync),
    may_act: &(dyn Fn() -> bool + Sync),
) -> StoreResult<Confirmed<()>> {
    if !may_act() {
        return Ok(Confirmed::Superseded);
    }
    tracing::debug!(action_key = %proof.effect_key, authority_fence = proof.authority_fence, write_fence, "Agent open receipt verified");
    let staged = tokio::select! {
        biased;
        () = wait_for_startup_custody_loss(executing_watch, clock) => None,
        s = stage_startup_receiver(worker, startup, proof) => s,
    };
    if !may_act() {
        return Ok(Confirmed::Superseded);
    }
    let started = Instant::now();
    let now = rfc3339_at(SystemTime::now());
    let store = &worker.dependencies.store;
    let receipt = store.publish_startup_ready(startup, proof, &now).await?;
    let action = startup_ready_action(receipt);
    match action {
        StartupReadyAction::ActivateThenNotify => {
            let _ = staged.map(StagedReceiver::activate);
            worker.startup_ready_committed(startup, started);
        }
        StartupReadyAction::Activate => {
            let _ = staged.map(StagedReceiver::activate);
        }
        StartupReadyAction::StaleFence
        | StartupReadyAction::Superseded
        | StartupReadyAction::ReportAborted
        | StartupReadyAction::ReportUnresolved => {}
    }
    startup_ready_confirmation(action).map_err(|refusal| {
        let message = match refusal {
            StartupReadyRefusal::Aborted => "Agent startup publication was aborted",
            StartupReadyRefusal::Unresolved => UNKNOWN_COMMIT,
        };
        SandboxStoreError::Unavailable(message.into())
    })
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

// formal: blocked — Apply startup_receiver_owner_matches and startup_reconnect_conversation_matches around attachment locking, reconnect and live custody samples.
async fn stage_startup_receiver<'a>(
    worker: &'a AgentWorker,
    s: &AgentStartupClaim,
    p: &AgentStartupReady,
) -> Option<StagedReceiver<'a>> {
    let auth = execution_authority().filter(|o| {
        startup_receiver_owner_matches(o.token.identity(), p.agent_id.as_str(), s.receiver_epoch)
            && o.is_current()
    })?;
    let rt_bind = s.sandbox.runtime.as_ref()?;
    let boot_id = rt_bind.boot_id.as_ref().filter(|b| !b.is_empty())?;
    let deps = &worker.dependencies;
    let caps = runtime_capabilities(deps.adapter.capabilities());
    caps.require(s.agent.capabilities.iter()).ok()?;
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
    auth.is_current().then_some(())?;
    let (tx, rx) = tokio::sync::mpsc::channel(UPDATE_BUFFER);
    let recon = deps
        .adapter
        .reconnect_agent_with_prompt(&rt, fence, &req, cid, None, tx);
    let fut = with_hosted_attachment_identity(id, recon);
    let ch = timeout(worker.config.open_timeout, fut).await.ok()?.ok()?;
    (startup_reconnect_conversation_matches(cid.as_str(), ch.conversation_id.as_deref())
        && auth.is_current())
    .then_some(())?;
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
        .ok()?;
    Some(StagedReceiver(reg, Some(att)))
}

// formal: blocked — Resample the watched lease and clock, then wait for a watch update or the timer selected by phase_b_budget_ms. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
async fn wait_for_startup_custody_loss(
    tracked: &TrackedLifecycleLease,
    clock: &(dyn Fn() -> i64 + Sync),
) {
    let mut watch = tracked.subscribe();
    loop {
        let rem = watch
            .borrow_and_update()
            .as_ref()
            .and_then(|c| phase_b_budget_ms(clock(), c.lease.lease_until_ms));
        match rem {
            Some(ms) => tokio::select! {
                changed = watch.changed() => { if changed.is_err() { break; } }
                () = sleep(Duration::from_millis(ms)) => {}
            },
            _ => break,
        }
    }
}
