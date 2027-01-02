use super::super::support::constructed;
use super::super::{
    restart::{confirmed_control_lease, wait_for_control_custody_loss},
    support::{
        effects::{AgentOperationClaim, ScopedAgentControls},
        AgentContext,
    },
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
use cma_operation_runner::fenced_timeout::{
    stop_agent::{execute_agent_stop, StopAgentPort},
    stop_agent_rules::{stop_wait_ms, StopDispatch, StopReply},
};
use layer2_core::agent_ownership::TrackedLifecycleLease;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};
use layer3_adapter::wire::v4::{StopAgentRequest, StopAgentResponse};

struct StopAttempt<'a> {
    worker: &'a AgentWorker,
    store: &'a crate::store::MongoSandboxStore,
    agent: &'a Agent,
    context: &'a AgentContext,
    lease: &'a ActiveOpLease,
    tracked: Option<&'a TrackedLifecycleLease>,
    request: StopAgentRequest,
    timeout: std::time::Duration,
}

// formal: blocked — Give custody loss priority over a simultaneous Stop reply. | async | Observe Tokio's biased poll order with both futures ready. | sandbox::agent_worker::cleanup::process::tests::stop_custody_wins_a_ready_reply
async fn stop_custody_race<T>(
    custody: impl std::future::Future,
    reply: impl std::future::Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = custody => None,
        reply = reply => Some(reply),
    }
}

impl StopAgentPort for StopAttempt<'_> {
    type Lease = ActiveOpLease;
    type Reply = StopAgentResponse;
    type Failure = layer3_adapter::AdapterError;
    type Receipt = DurableAgentControlReceipt;
    type Error = ExecError;

    async fn dispatch(&self) -> StopDispatch<Self::Reply, Self::Failure> {
        let clock =
            || Ok::<_, std::convert::Infallible>(mongodb::bson::DateTime::now().timestamp_millis());
        let Some(result) = stop_custody_race(
            wait_for_control_custody_loss(self.tracked, self.lease, &clock),
            tokio::time::timeout(
                self.timeout,
                self.worker
                    .dependencies
                    .adapter
                    .stop_agent(&self.context.runtime, &self.request),
            ),
        )
        .await
        else {
            return StopDispatch::CustodyLost;
        };
        StopDispatch::Reply(match result {
            Ok(Ok(reply)) => StopReply::Accepted(reply),
            Ok(Err(layer3_adapter::AdapterError::StaleFence { .. })) => StopReply::StaleFence,
            Ok(Err(layer3_adapter::AdapterError::AccessRevoked)) => StopReply::AccessRevoked,
            Ok(Err(error)) => StopReply::Failed(error),
            Err(_) => StopReply::TimedOut,
        })
    }

    fn confirm_lease(&self) -> Result<Self::Lease, Self::Error> {
        confirmed_control_lease(self.tracked, self.lease).map_err(Into::into)
    }

    fn validate_receipt(&self, reply: Self::Reply) -> Result<Self::Receipt, Self::Error> {
        DurableAgentControlReceipt::stop(&self.request, reply)
            .map_err(|_| ExecError::MismatchedProof)
    }

    async fn settle(
        &self,
        lease: Self::Lease,
        receipt: Self::Receipt,
    ) -> Result<Outcome, ExecError> {
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        let parents = self.context.publication_parents();
        let settled_at = layer2_core::now_rfc3339();
        let result = constructed(|| {
            self.store
                .settle_scoped_owner_stop(self.agent, &lease, &receipt, &parents, settled_at)
        })
        .await?;
        Ok(match result {
            TransitionOutcome::Applied => Outcome::Published,
            TransitionOutcome::StaleFence => Outcome::StaleFence,
            TransitionOutcome::Superseded => Outcome::Superseded,
        })
    }

    async fn retry(
        &self,
        lease: Self::Lease,
        failure: Self::Failure,
    ) -> Result<Outcome, ExecError> {
        constructed(|| {
            self.worker
                .retry_control_receiver(self.store, self.agent, &lease, failure)
        })
        .await
        .map_err(Into::into)
    }
}

impl AgentWorker {
    // formal: blocked — Read the claimed Agent and its receiver before dispatch. | async Store and runtime operations | The control helper rules qualify the actual claim and receiver observations. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_stop_first_prompt_restart_without_conflict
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
        };
        use cma_operation_runner::fenced_timeout::control_helper_rules::{
            control_claim_matches, ControlAgentIdentity,
        };
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
        use layer3_adapter::wire::FencedRequest;

        let operation: &OperationContext = &claim.context;
        let lease = &operation.lease;
        let OperationResource::Agent(id) = &operation.resource else {
            return Err(ExecError::MismatchedProof);
        };
        let id = layer2_core::AgentId(id.to_owned());
        if lease.op_kind == MajorOpKind::DeleteAgent {
            return constructed(|| self.run_claimed_agent_delete(store, claim, &id)).await;
        }
        let Some(agent) = self.dependencies.store.get_agent(&id).await? else {
            return Ok(Outcome::Superseded);
        };
        if !control_claim_matches(
            ControlAgentIdentity {
                owner: claim.owner.as_str(),
                sandbox: operation.sandbox_id.as_str(),
                workspace: claim.workspace_id.as_str(),
                worktree: claim.worktree_id.as_str(),
                status: claim.status,
            },
            ControlAgentIdentity {
                owner: agent.owner.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.worktree_id.as_str(),
                status: agent.status,
            },
            lease.op_kind,
        ) {
            return Ok(Outcome::Superseded);
        }

        if lease.op_kind == MajorOpKind::RestartAgent {
            use cma_operation_runner::fenced_timeout::restart_agent_rules::{
                restart_entry, RestartEntry,
            };
            let rolling_back = lease.phase == OpExecPhase::FencingRollback;
            let now = match restart_entry::<ExecError>(rolling_back, lease.deadline_at_ms, None) {
                RestartEntry::ResumeRollback => {
                    return constructed(|| self.run_scoped_restart_rollback(store, &agent, lease))
                        .await
                        .map_err(Into::into);
                }
                RestartEntry::SampleClock => std::time::SystemTime::now()
                    .duration_since(std::time::SystemTime::UNIX_EPOCH)
                    .ok()
                    .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                    .ok_or(ExecError::InvalidDeadline),
                _ => return Err(ExecError::InvalidDeadline),
            };
            return match restart_entry(rolling_back, lease.deadline_at_ms, Some(now)) {
                RestartEntry::ReserveRollback => constructed(|| {
                    self.reserve_and_run_restart_rollback(
                        store,
                        &agent,
                        lease,
                        RollbackCause::Deadline,
                        None,
                    )
                })
                .await
                .map_err(Into::into),
                RestartEntry::Execute => {
                    constructed(|| self.run_scoped_restart(store, &agent, lease))
                        .await
                        .map_err(Into::into)
                }
                RestartEntry::InvalidClock(error) => Err(error),
                _ => Err(ExecError::InvalidDeadline),
            };
        }

        use cma_operation_runner::fenced_timeout::control_helper_rules::{
            control_receiver, control_slot_matches, ControlReceiver, ControlReceiverStep,
            ObservedControlReceiver,
        };
        let target = match &operation.quiescence_target {
            QuiescenceTarget::AgentSlot {
                slot,
                authority_fence,
                ..
            } => Some((slot.as_str(), *authority_fence)),
            _ => None,
        };
        if !control_slot_matches(id.as_str(), lease.op_fence, lease.phase, target) {
            return Err(ExecError::MismatchedProof);
        }
        let QuiescenceTarget::AgentSlot {
            runtime_id,
            boot_id,
            ..
        } = &operation.quiescence_target
        else {
            return Err(ExecError::MismatchedProof);
        };
        // The parent reads and runtime inspection share Stop's receiver lease.
        let tracked = match self.track_control_lease(&agent, lease) {
            Ok(claim) => claim,
            Err(()) => return Ok(Outcome::StaleFence),
        };
        let context = constructed(|| self.control_context(&agent, lease))
            .await
            .map_err(|failure| {
                layer2_core::sandbox::store::SandboxStoreError::Unavailable(failure.to_string())
            })?;
        let expected = ControlReceiver {
            workspace: &claim.worktree.workspace,
            worktree: &claim.worktree.name,
            agent: agent.id.as_str(),
            runtime: runtime_id.as_str(),
            boot: boot_id.as_str(),
            generation: operation.runtime_generation,
            home: &claim.home_identity,
        };
        let mut observed = ObservedControlReceiver {
            workspace: &context.workspace.name,
            worktree: &context.worktree.name,
            assigned_agent: context
                .worktree
                .agent_id
                .as_ref()
                .map(|agent| agent.as_str()),
            runtime: context.sandbox.runtime.as_ref().map(|binding| {
                (
                    binding.runtime_id.as_str(),
                    binding.boot_id.as_deref(),
                    binding.provision_generation,
                )
            }),
            home: None,
            workspace_status: context.workspace.status,
            sandbox_status: context.sandbox.status,
        };
        if !matches!(
            control_receiver(&expected, &observed),
            ControlReceiverStep::ReadHome
        ) {
            return Ok(Outcome::Superseded);
        }
        let home = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok());
        observed.home = Some(home.as_deref());
        match control_receiver(&expected, &observed) {
            ControlReceiverStep::Proceed => {}
            ControlReceiverStep::AwaitingQuiescence => return Ok(Outcome::AwaitingQuiescence),
            _ => return Ok(Outcome::Superseded),
        }

        let started = std::time::SystemTime::now();
        let now_ms = started
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(ExecError::InvalidDeadline)?;
        // Stop still owes receiver finality after its initial
        // execution budget. Bound each reconciliation attempt by its custody.
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        let Some(remaining_ms) = stop_wait_ms(
            tracked.is_some(),
            now_ms,
            lease.deadline_at_ms,
            current.lease_until_ms,
        ) else {
            return Ok(Outcome::AwaitingQuiescence);
        };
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
        let attempt = StopAttempt {
            worker: self,
            store,
            agent: &agent,
            context: &context,
            lease,
            tracked: tracked.as_deref(),
            request,
            timeout,
        };
        constructed(|| execute_agent_stop(&attempt)).await
    }
    // Replica case: sandbox::agent_worker_tests::cleanup_scheduling_tests::cleanup_continuation_recovers_lost_purge_reply_with_the_same_key
    // formal: open — Join the renewed claim and log tail to the guarded retry publication.
    pub(super) async fn retry_control_receiver(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &layer2_core::sandbox::Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        error: layer3_adapter::AdapterError,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Outcome,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use crate::sandbox::worker::fenced_timeout::confirmed_transition;
        use layer2_core::sandbox::store::{AgentLogStore as _, AgentStore as _};

        use cma_operation_runner::fenced_timeout::agent_cleanup_retry_rules::{
            cleanup_retry_custody, cleanup_retry_delay, CleanupRetryCustody, CleanupRetryDelay,
            CleanupRetryRead,
        };

        let current = store.get_agent(&agent.id).await?;
        let (current, live) = match cleanup_retry_custody(
            lease,
            current.as_ref().map(|current| CleanupRetryRead {
                agent: current,
                fence: current.operation_fence(),
                lease: current.operation_lease(),
            }),
        ) {
            CleanupRetryCustody::Superseded => return Ok(Outcome::Superseded),
            CleanupRetryCustody::StaleFence => return Ok(Outcome::StaleFence),
            CleanupRetryCustody::CheckMetadata { agent, lease } => (agent, lease),
        };
        if !super::super::cleanup_retry::same_cleanup_claim(
            agent,
            current,
            &lease.owner_member,
            std::time::SystemTime::now(),
        ) {
            return Ok(Outcome::Superseded);
        }
        let agent = current;
        let lease = live;
        let failure = super::super::support::cleanup_failure(error);
        let base_delay = match cleanup_retry_delay(
            lease.op_kind,
            failure.is_runtime_hold(),
            self.config.retry_delay.as_nanos(),
        ) {
            CleanupRetryDelay::Configured => self.config.retry_delay,
            CleanupRetryDelay::RuntimeHoldMinimum => std::time::Duration::from_secs(30),
            CleanupRetryDelay::StopMaximum => std::time::Duration::from_secs(1),
        };
        let decision = self.retry_decision(agent, &failure, base_delay);
        // The guarded writer preserves configured delays above its normal cap.
        // Use the parked interval as that floor once maintenance exhausts its budget.
        let base_delay = if decision.parked {
            decision.delay
        } else {
            base_delay
        };
        let tail = store
            .agent_log_entry(&agent.id, agent.conversation.last_seq)
            .await?;
        let result = store
            .retry_scoped_agent_control(agent, lease, tail.as_ref(), failure.class(), base_delay)
            .await?;
        tracing::debug!(
            agent_id = %agent.id,
            operation_id = %lease.op_id,
            ?result,
            "Processed Agent control receiver retry"
        );
        Ok(confirmed_transition(result).resolve(Outcome::RetryScheduled))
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
        if workspace_wait_revision.is_some() {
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
        let runtime = sandbox.runtime.as_ref().ok_or_else(invalid)?;
        let runtime_generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(invalid)?;
        let boot_id = runtime
            .boot_id
            .clone()
            .filter(|boot| !boot.is_empty())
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
                runtime_id: runtime.runtime_id.clone(),
                boot_id,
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
        if !layer2_core::agent_ownership::execution_owner().is_some_and(|owner| {
            owner.agent_id.as_str() == id
                && owner.instance_id == claim.context.lease.owner_member
                && owner.epoch == claim.context.owner_epoch
        }) {
            return Ok(Confirmed::StaleFence);
        }
        if self
            .store
            .scoped_agent_control_custody(&layer2_core::AgentId(id.clone()), &claim.context.lease)
            .await?
        {
            Ok(Confirmed::Applied(()))
        } else {
            Ok(Confirmed::Superseded)
        }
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

#[cfg(test)]
mod tests {
    use super::stop_custody_race;
    use std::future::{pending, ready};

    #[tokio::test]
    async fn stop_custody_wins_a_ready_reply() {
        assert_eq!(stop_custody_race(ready(()), ready(7)).await, None);
        assert_eq!(stop_custody_race(pending::<()>(), ready(7)).await, Some(7));
    }
}
