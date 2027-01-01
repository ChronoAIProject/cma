use super::super::support::constructed;
use super::super::{
    restart::{confirmed_control_lease, wait_for_control_custody_loss},
    support::effects::{AgentOperationClaim, ScopedAgentControls},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::{Confirmed, ExecError, Outcome};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{
    delete_agent::{execute_agent_delete, DeleteAgentPort},
    delete_agent_rules::DeletePurgeFailure,
    stop_agent::{execute_agent_stop, StopAgentPort},
    stop_agent_rules::{StopDispatch, StopReply},
};
use layer2_core::agent_ownership::TrackedLifecycleLease;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, AgentLogEntry,
};
use layer2_core::AgentId;
use layer3_adapter::{
    wire::v4::{
        PurgeAgentSlotRequest, PurgeAgentSlotResponse, StopAgentRequest, StopAgentResponse,
    },
    AdapterError,
};

use cma_sandbox_ops::agent_worker::{
    control_retry::{run_control_retry, ControlRetryConfig, ControlRetryPort},
    scoped_control_rules::{
        scoped_agent_control_claim_matches, scoped_control_claim_read,
        scoped_control_claim_runtime, scoped_control_confirmation, scoped_restart_route,
        AgentControlKind, AgentControlLineage, ScopedAgentControlRoute, ScopedControlConfirmation,
    },
    scoped_stop_delete::{
        dispatch_scoped_stop_delete, ScopedStopDeletePort, ScopedStopDeleteTarget,
    },
};

struct StopAgentEffects<'a> {
    worker: &'a AgentWorker,
    store: &'a crate::store::MongoSandboxStore,
    agent: &'a Agent,
    context: &'a cma_sandbox_ops::agent_worker::support::AgentContext,
    tracked: Option<&'a TrackedLifecycleLease>,
    admitted: &'a ActiveOpLease,
    request: StopAgentRequest,
    timeout: std::time::Duration,
}

impl StopAgentPort for StopAgentEffects<'_> {
    type Lease = ActiveOpLease;
    type Reply = StopAgentResponse;
    type Retry = AdapterError;
    type Receipt = DurableAgentControlReceipt;
    type Error = ExecError;

    async fn dispatch(&self) -> StopDispatch<Self::Reply, Self::Retry> {
        let clock = || mongodb::bson::DateTime::now().timestamp_millis();
        let result = tokio::select! {
            biased;
            _ = wait_for_control_custody_loss(self.tracked, self.admitted, &clock) => {
                return StopDispatch::CustodyLost;
            }
            reply = tokio::time::timeout(
                self.timeout,
                self.worker.dependencies.adapter.stop_agent(&self.context.runtime, &self.request),
            ) => reply,
        };
        StopDispatch::Reply(match result {
            Ok(Ok(reply)) => StopReply::Accepted(reply),
            Ok(Err(AdapterError::StaleFence { .. })) => StopReply::StaleFence,
            Ok(Err(AdapterError::AccessRevoked)) => StopReply::AccessRevoked,
            Ok(Err(error)) => StopReply::Failed(error),
            Err(_) => StopReply::TimedOut,
        })
    }

    fn confirm_lease(&self) -> Result<Self::Lease, Self::Error> {
        confirmed_control_lease(self.tracked, self.admitted).map_err(Into::into)
    }

    fn validate_receipt(&self, reply: Self::Reply) -> Result<Self::Receipt, Self::Error> {
        DurableAgentControlReceipt::stop(&self.request, reply)
            .map_err(|_| ExecError::MismatchedProof)
    }

    async fn settle(
        &self,
        lease: Self::Lease,
        receipt: Self::Receipt,
    ) -> Result<Outcome, Self::Error> {
        let parents = self.context.publication_parents();
        let settled_at = layer2_core::now_rfc3339();
        let terminal = constructed(|| {
            self.store
                .settle_scoped_owner_stop(self.agent, &lease, &receipt, &parents, settled_at)
        })
        .await?;
        let confirmation = match terminal {
            TransitionOutcome::Applied => Confirmed::Applied(()),
            TransitionOutcome::StaleFence => Confirmed::StaleFence,
            TransitionOutcome::Superseded => Confirmed::Superseded,
        };
        Ok(confirmation.resolve(Outcome::Published))
    }

    async fn retry(&self, lease: Self::Lease, error: Self::Retry) -> Result<Outcome, Self::Error> {
        constructed(|| {
            self.worker
                .retry_control_receiver(self.store, self.agent, &lease, error)
        })
        .await
        .map_err(Into::into)
    }
}

struct DeleteAgentEffects<'a> {
    worker: &'a AgentWorker,
    store: &'a crate::store::MongoSandboxStore,
    agent: &'a Agent,
    context: &'a cma_sandbox_ops::agent_worker::support::AgentContext,
    admitted: &'a ActiveOpLease,
    request: PurgeAgentSlotRequest,
    timeout: std::time::Duration,
}

impl DeleteAgentPort for DeleteAgentEffects<'_> {
    type Receipt = PurgeAgentSlotResponse;
    type Retry = AdapterError;
    type Error = ExecError;

    async fn purge(&self) -> Result<Option<Self::Receipt>, DeletePurgeFailure<Self::Retry>> {
        match tokio::time::timeout(
            self.timeout,
            self.worker
                .dependencies
                .adapter
                .purge_agent_slot(&self.context.runtime, &self.request),
        )
        .await
        {
            Ok(Ok(receipt)) => Ok(Some(receipt)),
            Ok(Err(AdapterError::StaleFence { .. })) => Err(DeletePurgeFailure::StaleFence),
            Ok(Err(AdapterError::AccessRevoked)) => Err(DeletePurgeFailure::AccessRevoked),
            Ok(Err(error)) => Err(DeletePurgeFailure::Retryable(error)),
            Err(_) => Ok(None),
        }
    }

    async fn settle(&self, receipt: Self::Receipt) -> Result<Outcome, Self::Error> {
        let finished_at = layer2_core::now_rfc3339();
        let result = constructed(|| {
            self.store.finish_active_agent_delete(
                self.agent,
                self.admitted,
                &self.request,
                &receipt,
                &finished_at,
            )
        })
        .await?;
        let confirmed = match result {
            TransitionOutcome::Applied => Confirmed::Applied(()),
            TransitionOutcome::StaleFence => Confirmed::StaleFence,
            TransitionOutcome::Superseded => Confirmed::Superseded,
        };
        Ok(confirmed.resolve(Outcome::Published))
    }

    async fn retry(&self, error: Self::Retry) -> Result<Outcome, Self::Error> {
        constructed(|| {
            self.worker
                .retry_control_receiver(self.store, self.agent, self.admitted, error)
        })
        .await
        .map_err(Into::into)
    }
}

impl AgentWorker {
    pub(in crate::sandbox) async fn run_claimed_agent_control(
        &self,
        store: &crate::store::MongoSandboxStore,
        claim: &AgentOperationClaim,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Outcome,
        crate::sandbox::worker::fenced_timeout::ExecError,
    > {
        use crate::sandbox::worker::fenced_timeout::{
            OperationContext, OperationResource, RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
        };
        use layer2_core::sandbox::lifecycle::MajorOpKind;
        let operation: &OperationContext = &claim.context;
        let lease = &operation.lease;
        let OperationResource::Agent(id) = &operation.resource else {
            return Err(ExecError::MismatchedProof);
        };
        let id = layer2_core::AgentId(id.to_owned());
        let Some(agent) = self.dependencies.store.get_agent(&id).await? else {
            return Ok(Outcome::Superseded);
        };
        let kind = match lease.op_kind {
            MajorOpKind::StopAgent => AgentControlKind::Stop,
            MajorOpKind::RestartAgent => AgentControlKind::Restart,
            MajorOpKind::DeleteAgent => AgentControlKind::Delete,
            _ => AgentControlKind::Other,
        };
        if !scoped_agent_control_claim_matches(
            AgentControlLineage {
                owner: agent.owner.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.worktree_id.as_str(),
                status: agent.status.as_str(),
            },
            AgentControlLineage {
                owner: claim.owner.as_str(),
                sandbox: operation.sandbox_id.as_str(),
                workspace: claim.workspace_id.as_str(),
                worktree: claim.worktree_id.as_str(),
                status: claim.status.as_str(),
            },
            kind,
        ) {
            return Ok(Outcome::Superseded);
        }

        let route = |now| {
            scoped_restart_route(
                lease.op_kind,
                lease.phase,
                now,
                lease.deadline_at_ms,
                RESTART_AGENT_ROLLBACK_HEADROOM_MS,
            )
        };
        let first = route(None);
        let next = if first == ScopedAgentControlRoute::ReadRestartClock {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                .ok_or(ExecError::InvalidDeadline)?;
            route(Some(now_ms))
        } else {
            first
        };
        match next {
            ScopedAgentControlRoute::ExistingRestartRollback => {
                return constructed(|| self.run_scoped_restart_rollback(store, &agent, lease))
                    .await
                    .map_err(Into::into);
            }
            ScopedAgentControlRoute::ReserveRestartRollback => {
                return constructed(|| {
                    self.reserve_and_run_restart_rollback(
                        store,
                        &agent,
                        lease,
                        RollbackCause::Deadline,
                        None,
                    )
                })
                .await
                .map_err(Into::into);
            }
            ScopedAgentControlRoute::Restart => {
                return constructed(|| self.run_scoped_restart(store, &agent, lease))
                    .await
                    .map_err(Into::into);
            }
            ScopedAgentControlRoute::StopOrDelete => {}
            ScopedAgentControlRoute::ReadRestartClock => return Err(ExecError::InvalidDeadline),
        }

        dispatch_scoped_stop_delete(
            &ScopedStopDeleteEffects {
                worker: self,
                store,
            },
            ScopedStopDeleteTarget {
                operation,
                agent: &agent,
                worktree: &claim.worktree,
                home_identity: &claim.home_identity,
            },
        )
        .await
    }
    // formal: blocked — Bind the existing Store and worker retry settings to the scoped retry driver. | application Store and wall clock | cma_sandbox_ops::agent_worker::control_retry::run_control_retry | scoped_agent_control::control_retry_preserves_custody_and_tail_order
    async fn retry_control_receiver(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        error: AdapterError,
    ) -> Result<Outcome, SandboxStoreError> {
        run_control_retry(
            &ControlRetryEffects(store),
            agent,
            lease,
            error,
            ControlRetryConfig {
                delay: self.config.retry_delay,
                policy_enabled: self.config.work_retry_policy_enabled,
            },
            std::time::SystemTime::now,
        )
        .await
    }
}

struct ScopedStopDeleteEffects<'a> {
    worker: &'a AgentWorker,
    store: &'a crate::store::MongoSandboxStore,
}

impl ScopedStopDeletePort for ScopedStopDeleteEffects<'_> {
    // formal: blocked — Track the original Stop lease before original context reads. | live ownership coordinator | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    fn track(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<std::sync::Arc<TrackedLifecycleLease>>, ()> {
        self.worker.track_control_lease(agent, lease)
    }

    // formal: blocked — Carry the original context observation and Store error. | Store and runtime reads | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    async fn context(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<cma_sandbox_ops::agent_worker::support::AgentContext, SandboxStoreError> {
        constructed(|| self.worker.control_context(agent, lease))
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))
    }

    // formal: blocked — Sample the same local wall clock in signed Unix milliseconds. | SystemTime clock | scoped_stop_delete_budget | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    fn clock_ms(&self) -> Option<i64> {
        std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
    }

    // formal: blocked — Qualify the same receiver lease from its active watch. | live ownership watch | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    fn confirm(
        &self,
        tracked: Option<&TrackedLifecycleLease>,
        lease: &ActiveOpLease,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        confirmed_control_lease(tracked, lease)
    }

    // formal: blocked — Fence the same Agent and runtime generation at the admitted operation fence. | application live registry | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    fn fence(&self, agent: &AgentId, generation: Option<u64>, fence: u64) {
        self.worker
            .dependencies
            .registry
            .fence(agent, generation, fence);
    }

    // formal: blocked — Run the original Stop effect through its existing private receipt and Store ports. | Adapter and MongoDB futures | execute_agent_stop | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    async fn stop(
        &self,
        target: &ScopedStopDeleteTarget<'_>,
        context: &cma_sandbox_ops::agent_worker::support::AgentContext,
        tracked: Option<&TrackedLifecycleLease>,
        request: StopAgentRequest,
        timeout: std::time::Duration,
    ) -> Result<Outcome, ExecError> {
        execute_agent_stop(&StopAgentEffects {
            worker: self.worker,
            store: self.store,
            agent: target.agent,
            context,
            tracked,
            admitted: &target.operation.lease,
            request,
            timeout,
        })
        .await
    }

    // formal: blocked — Run the original Delete effect through its existing purge and Store ports. | Adapter and MongoDB futures | execute_agent_delete | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
    async fn delete(
        &self,
        target: &ScopedStopDeleteTarget<'_>,
        context: &cma_sandbox_ops::agent_worker::support::AgentContext,
        request: PurgeAgentSlotRequest,
        timeout: std::time::Duration,
    ) -> Result<Outcome, ExecError> {
        execute_agent_delete(&DeleteAgentEffects {
            worker: self.worker,
            store: self.store,
            agent: target.agent,
            context,
            admitted: &target.operation.lease,
            request,
            timeout,
        })
        .await
    }
}

struct ControlRetryEffects<'a>(&'a crate::store::MongoSandboxStore);

impl ControlRetryPort for ControlRetryEffects<'_> {
    // formal: blocked — Read the original Agent through the concrete MongoDB Store. | MongoDB Agent read | scoped_agent_control::control_retry_preserves_custody_and_tail_order
    async fn read_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        use layer2_core::sandbox::store::AgentStore as _;

        self.0.get_agent(id).await
    }

    // formal: blocked — Read the original current Agent and log sequence. | MongoDB Agent log read | scoped_agent_control::control_retry_preserves_custody_and_tail_order
    async fn read_tail(
        &self,
        id: &AgentId,
        sequence: u64,
    ) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
        use layer2_core::sandbox::store::AgentLogStore as _;

        self.0.agent_log_entry(id, sequence).await
    }

    // formal: blocked — Forward the original qualified Agent, lease, tail, class and delay to the fenced writer. | MongoDB write and tracing | Confirmed::resolve | scoped_agent_control::control_retry_preserves_custody_and_tail_order
    async fn write_retry(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        tail: Option<&AgentLogEntry>,
        failure_class: &str,
        delay: std::time::Duration,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let result = self
            .0
            .retry_scoped_agent_control(agent, lease, tail, failure_class, delay)
            .await?;
        tracing::debug!(
            agent_id = %agent.id,
            operation_id = %lease.op_id,
            ?result,
            "Processed Agent control receiver retry"
        );
        Ok(super::super::restart_rollback_ports::confirmed_transition(
            result,
            (),
        ))
    }
}

struct MongoAgentControls {
    store: std::sync::Arc<crate::store::MongoSandboxStore>,
    worker: std::sync::Weak<AgentWorker>,
}

impl AgentWorker {
    pub(crate) fn mongo_controls(
        self: &std::sync::Arc<Self>,
        store: std::sync::Arc<crate::store::MongoSandboxStore>,
    ) -> std::sync::Arc<dyn ScopedAgentControls> {
        std::sync::Arc::new(MongoAgentControls {
            store,
            worker: std::sync::Arc::downgrade(self),
        })
    }
}

#[async_trait::async_trait]
impl ScopedAgentControls for MongoAgentControls {
    async fn due_control_in(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        now: std::time::SystemTime,
        limit: u16,
        receiver_holds: &std::collections::BTreeSet<layer2_core::AgentId>,
    ) -> Result<
        Vec<layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        self.store
            .due_scoped_agent_controls(scope, now, limit, receiver_holds)
            .await
    }

    // formal: blocked — The original Workspace-wait revision gates the Store claim. Bind the same runtime before reading its Home. | MongoDB read and Home attachment | scoped_control_claim_read, scoped_control_claim_runtime | scoped_agent_control::claim_requires_ordinary_work_and_original_runtime
    async fn claim_control_in(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        now: std::time::SystemTime,
        workspace_wait_revision: Option<u64>,
    ) -> Result<Option<AgentOperationClaim>, layer2_core::sandbox::store::SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{
            OperationContext, OperationResource, QuiescenceTarget,
        };
        use layer2_core::sandbox::store::SandboxStoreError;
        if !scoped_control_claim_read(workspace_wait_revision) {
            return Ok(None);
        }
        let Some((agent, sandbox, workspace, tree, lease, status, owner_epoch)) = self
            .store
            .claim_scoped_agent_control(scope, candidate, now)
            .await?
        else {
            return Ok(None);
        };
        let invalid = || {
            SandboxStoreError::InvalidTransaction("Agent control claim lacks a retained runtime")
        };
        let (runtime_id, runtime_generation, boot_id) =
            scoped_control_claim_runtime(sandbox.runtime.as_ref().map(|runtime| {
                (
                    runtime.runtime_id.as_str(),
                    runtime.provision_generation,
                    runtime.boot_id.as_deref(),
                )
            }))
            .ok_or_else(invalid)?;
        let home_identity = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?
            .identity()
            .map_err(|_| invalid())?;
        let context = OperationContext {
            sandbox_id: sandbox.id,
            resource: OperationResource::Agent(agent.id.to_string()),
            owner_epoch,
            runtime_generation,
            attempt: agent.work.attempts,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: runtime_id.to_owned(),
                boot_id: boot_id.to_owned(),
                slot: agent.id.to_string(),
                authority_fence: lease.op_fence,
            },
            lease,
        };
        Ok(Some(AgentOperationClaim {
            startup: None,
            context,
            status,
            owner: agent.owner,
            workspace_id: workspace.id,
            worktree_id: tree.id,
            worktree: layer3_adapter::wire::v4::WorktreeTarget {
                workspace: workspace.name,
                name: tree.name,
            },
            home_identity,
        }))
    }

    // formal: blocked — Observe the actual task-local owner and read durable custody only for the qualified Agent. | task-local ownership and MongoDB read | scoped_control_confirmation | scoped_agent_control::control_confirmation_binds_original_owner_before_readback
    async fn confirm_claim(
        &self,
        claim: &AgentOperationClaim,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        let OperationResource::Agent(id) = &claim.context.resource else {
            return Ok(Confirmed::Superseded);
        };
        let owner = layer2_core::agent_ownership::execution_owner();
        let qualify = |result| {
            scoped_control_confirmation(
                Some(id),
                &claim.context.lease.owner_member,
                claim.context.owner_epoch,
                owner.as_ref().map(|owner| {
                    (
                        owner.agent_id.as_str(),
                        owner.instance_id.as_str(),
                        owner.epoch,
                    )
                }),
                result,
            )
        };
        let outcome = match qualify(None) {
            ScopedControlConfirmation::ReadStore(agent) => {
                let confirmed = self
                    .store
                    .scoped_agent_control_custody(
                        &layer2_core::AgentId(agent.to_owned()),
                        &claim.context.lease,
                    )
                    .await?;
                qualify(Some(confirmed))
            }
            refusal => refusal,
        };
        Ok(match outcome {
            ScopedControlConfirmation::Applied => Confirmed::Applied(()),
            ScopedControlConfirmation::StaleFence => Confirmed::StaleFence,
            ScopedControlConfirmation::Superseded | ScopedControlConfirmation::ReadStore(_) => {
                Confirmed::Superseded
            }
        })
    }

    async fn run_control(
        &self,
        claim: &AgentOperationClaim,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Outcome,
        crate::sandbox::worker::fenced_timeout::ExecError,
    > {
        let worker = self.worker.upgrade().ok_or_else(|| {
            layer2_core::sandbox::store::SandboxStoreError::Unavailable(
                "Agent worker stopped".into(),
            )
        })?;
        constructed(|| worker.run_claimed_agent_control(&self.store, claim)).await
    }
}
