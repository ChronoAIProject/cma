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
    control_retry::publish_control_retry,
    control_retry_custody::{control_retry_custody, ControlRetryCustody},
    delete_agent::{execute_agent_delete, DeleteAgentPort},
    delete_agent_rules::{control_retry_delay, control_retry_write_delay, DeletePurgeFailure},
    stop_agent::{execute_agent_stop, StopAgentPort},
    stop_agent_rules::{StopDispatch, StopReply},
};
use layer2_core::agent_ownership::TrackedLifecycleLease;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent, AgentLogEntry};
use layer3_adapter::{
    wire::v4::{
        PurgeAgentSlotRequest, PurgeAgentSlotResponse, StopAgentRequest, StopAgentResponse,
    },
    AdapterError,
};

use cma_sandbox_ops::agent_worker::{
    restart_rules::restart_remaining_ms,
    scoped_control_rules::{
        scoped_agent_control_claim_matches, scoped_agent_control_slot_matches,
        scoped_control_claim_read, scoped_control_claim_runtime, scoped_control_confirmation,
        scoped_control_retained_binding, scoped_restart_route, stop_delete_cutoff,
        stop_delete_parent_action, AgentControlContext, AgentControlKind, AgentControlLineage,
        AgentControlTarget, ScopedAgentControlRoute, ScopedControlConfirmation, StopDeleteParent,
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
            OperationContext, OperationResource, QuiescenceTarget, RollbackCause,
            RESTART_AGENT_ROLLBACK_HEADROOM_MS,
        };
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        use layer3_adapter::wire::v4::{
            MutationProvenance, PurgeAgentSlotPayload, RuntimeIdentity, StopAgentPayload,
        };
        use layer3_adapter::wire::FencedRequest;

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

        let &QuiescenceTarget::AgentSlot {
            ref runtime_id,
            ref boot_id,
            ref slot,
            authority_fence,
        } = &operation.quiescence_target
        else {
            return Err(ExecError::MismatchedProof);
        };
        if !scoped_agent_control_slot_matches(
            slot,
            id.as_str(),
            lease.op_fence,
            authority_fence,
            lease.phase == OpExecPhase::Executing,
        ) {
            return Err(ExecError::MismatchedProof);
        }
        // The parent reads and runtime inspection share Stop's receiver lease.
        let tracked = if lease.op_kind == MajorOpKind::StopAgent {
            match self.track_control_lease(&agent, lease) {
                Ok(claim) => claim,
                Err(()) => return Ok(Outcome::StaleFence),
            }
        } else {
            None
        };
        let context = constructed(|| self.control_context(&agent, lease))
            .await
            .map_err(|failure| {
                layer2_core::sandbox::store::SandboxStoreError::Unavailable(failure.to_string())
            })?;
        if !scoped_control_retained_binding(
            &AgentControlTarget {
                runtime: runtime_id,
                boot: boot_id,
                generation: operation.runtime_generation,
                workspace_name: &claim.worktree.workspace,
                worktree_name: &claim.worktree.name,
                agent: agent.id.as_str(),
            },
            &AgentControlContext {
                runtime: context.sandbox.runtime.as_ref().map(|binding| {
                    (
                        binding.runtime_id.as_str(),
                        binding.boot_id.as_deref(),
                        binding.provision_generation,
                    )
                }),
                workspace_name: &context.workspace.name,
                worktree_name: &context.worktree.name,
                agent: context
                    .worktree
                    .agent_id
                    .as_ref()
                    .map(|agent| agent.as_str()),
            },
            &claim.home_identity,
            || {
                context
                    .sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .and_then(|home| home.attachment())
                    .and_then(|home| home.identity().ok())
            },
        ) {
            return Ok(Outcome::Superseded);
        }
        match stop_delete_parent_action(
            kind,
            context.workspace.status.as_str(),
            context.sandbox.status.as_str(),
        ) {
            StopDeleteParent::Dispatch => {}
            StopDeleteParent::Superseded => return Ok(Outcome::Superseded),
            StopDeleteParent::AwaitQuiescence => return Ok(Outcome::AwaitingQuiescence),
        }

        let started = std::time::SystemTime::now();
        let now_ms = started
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(ExecError::InvalidDeadline)?;
        // Stop and Delete still owe receiver finality after their initial
        // execution budget. Bound each reconciliation attempt by its custody.
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        let cutoff = stop_delete_cutoff(
            tracked.is_some(),
            now_ms,
            lease.deadline_at_ms,
            current.lease_until_ms,
        );
        let remaining_ms = restart_remaining_ms(cutoff, now_ms);
        if remaining_ms == 0 {
            return Ok(Outcome::AwaitingQuiescence);
        }
        self.dependencies.registry.fence(
            &id,
            agent.conversation.runtime_generation,
            lease.op_fence,
        );
        let timeout = std::time::Duration::from_millis(remaining_ms);
        let provenance = MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: agent.sandbox_id.to_string(),
                generation: operation.runtime_generation,
                home_identity: claim.home_identity.clone(),
                boot_id: boot_id.clone(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        };
        match lease.op_kind {
            MajorOpKind::StopAgent => {
                let request = FencedRequest::new_v4(
                    lease.op_fence,
                    StopAgentPayload {
                        rt_op_id: lease
                            .effect_keys(id.as_str())
                            .supervisor_operation_key("stop_agent")
                            .to_string(),
                        slot: layer3_adapter::AgentSlot::new(id.as_str()),
                    },
                    provenance,
                );
                execute_agent_stop(&StopAgentEffects {
                    worker: self,
                    store,
                    agent: &agent,
                    context: &context,
                    tracked: tracked.as_deref(),
                    admitted: lease,
                    request,
                    timeout,
                })
                .await
            }
            MajorOpKind::DeleteAgent => {
                let request = FencedRequest::new_v4(
                    lease.op_fence,
                    PurgeAgentSlotPayload {
                        rt_op_id: lease
                            .effect_keys(id.as_str())
                            .supervisor_operation_key("purge_agent_slot")
                            .to_string(),
                        slot: layer3_adapter::AgentSlot::new(id.as_str()),
                        worktree: Some(claim.worktree.clone()),
                    },
                    provenance,
                );
                execute_agent_delete(&DeleteAgentEffects {
                    worker: self,
                    store,
                    agent: &agent,
                    context: &context,
                    admitted: lease,
                    request,
                    timeout,
                })
                .await
            }
            _ => Err(ExecError::MismatchedProof),
        }
    }
    async fn retry_control_receiver(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &layer2_core::sandbox::Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        error: layer3_adapter::AdapterError,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Outcome,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use crate::sandbox::worker::fenced_timeout::Outcome;
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        use layer2_core::sandbox::store::{AgentLogStore as _, AgentStore as _};

        let Some(current) = store.get_agent(&agent.id).await? else {
            return Ok(Outcome::Superseded);
        };
        let live = match control_retry_custody(
            current.operation_fence(),
            current.operation_lease(),
            lease,
        ) {
            ControlRetryCustody::StaleFence => return Ok(Outcome::StaleFence),
            ControlRetryCustody::Superseded => return Ok(Outcome::Superseded),
            ControlRetryCustody::CheckClaim(live) => live,
        };
        if !super::super::cleanup_retry::same_cleanup_claim(
            agent,
            &current,
            &lease.owner_member,
            std::time::SystemTime::now(),
        ) {
            return Ok(Outcome::Superseded);
        }
        let agent = &current;
        let lease = live;

        let failure = super::super::support::cleanup_failure(error);
        let configured = self.config.retry_delay;
        let base_delay = control_retry_delay(
            failure.is_runtime_hold(),
            lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent,
            configured.as_nanos(),
        )
        .map_or(configured, std::time::Duration::from_secs);
        let decision = self.retry_decision(agent, &failure, base_delay);
        // The guarded writer preserves configured delays above its normal cap.
        // Use the parked interval as that floor once maintenance exhausts its budget.
        let base_delay = control_retry_write_delay(base_delay, decision.delay, decision.parked);
        publish_control_retry(
            store.agent_log_entry(&agent.id, agent.conversation.last_seq),
            async |tail: Option<AgentLogEntry>| {
                let result = store
                    .retry_scoped_agent_control(
                        agent,
                        lease,
                        tail.as_ref(),
                        failure.class(),
                        base_delay,
                    )
                    .await?;
                tracing::debug!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    ?result,
                    "Processed Agent control receiver retry"
                );
                Ok(match result {
                    TransitionOutcome::Applied => Confirmed::Applied(()),
                    TransitionOutcome::StaleFence => Confirmed::StaleFence,
                    TransitionOutcome::Superseded => Confirmed::Superseded,
                })
            },
        )
        .await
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
