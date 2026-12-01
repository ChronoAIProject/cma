//! Reconcile the exact Open on the runtime named by the admitted restart.
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::{
    store::{AgentRuntimeLineage, SandboxStoreError},
    Agent,
};
#[cfg(test)]
use layer2_core::{
    rfc3339_at,
    sandbox::{
        lifecycle::OpExecPhase,
        store::{
            missing_runtime_restart_teardown_is_eligible, AgentRestartTeardown,
            AgentRestartTeardownProof, AgentRestartTeardownPublication, AgentStopReceipt,
            AgentWorkPublicationLineage, AgentWorkPublicationParents,
        },
        Sandbox,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentSlot};

#[cfg(test)]
use super::support::{claimed_fence, validate_lineage, WorkerFailure};
use super::AgentWorker;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;

pub(super) fn runtime_identity(value: &AgentRuntimeLineage) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: value.sandbox_id.to_string(),
        generation: value.generation,
        home_identity: value.home_identity.clone(),
        boot_id: value.boot_id.clone(),
    }
}

#[cfg(test)]
impl AgentWorker {
    pub(super) async fn restart_teardown(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let teardown = self
            .dependencies
            .store
            .agent_restart_teardown(&agent)
            .await?;
        let Some(sandbox) = self
            .dependencies
            .store
            .get_sandbox(&agent.sandbox_id)
            .await?
        else {
            return self
                .retry_restart_teardown(agent, now + started.elapsed())
                .await;
        };
        let source = teardown
            .acceptance
            .source
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if teardown.lease.phase != OpExecPhase::FencingRollback {
            return Err(SandboxStoreError::Conflict);
        }
        if missing_runtime_restart_teardown_is_eligible(&agent, &sandbox, &source.stop.runtime) {
            return self
                .settle_missing_runtime_restart_teardown(agent, teardown, &sandbox, now, started)
                .await;
        }
        let context = match self.context_with_parent(&agent, Some(sandbox)).await {
            Ok(context) => context,
            Err(_) => {
                return self
                    .retry_restart_teardown(agent, now + started.elapsed())
                    .await;
            }
        };
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let expires = agent
            .work
            .lease
            .as_ref()
            .and_then(|lease| seconds_from_rfc3339(&lease.expires_at))
            .ok_or(SandboxStoreError::Conflict)?;
        let sent_at = seconds_from_rfc3339(&rfc3339_at(now + started.elapsed()))
            .ok_or(SandboxStoreError::Conflict)?;
        if sent_at >= expires {
            return Err(SandboxStoreError::Conflict);
        }
        let authority_fence = teardown
            .lease
            .op_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let originating_fence = teardown.lease.originating_fence();
        let request = FencedRequest::new_v4(
            authority_fence,
            StopAgentPayload {
                rt_op_id: teardown
                    .lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_rollback_stop")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence,
                runtime: runtime_identity(&source.stop.runtime),
                workspace_id: Some(agent.workspace_id.to_string()),
            },
        );
        let prove = async {
            let reply = self
                .dependencies
                .adapter
                .stop_agent(&context.runtime, &request)
                .await?;
            DurableAgentControlReceipt::stop(&request, reply).map(|_| ())
        };
        let timeout = Duration::from_secs(expires - sent_at).min(self.config.open_timeout);
        match tokio::time::timeout(timeout, prove).await {
            Ok(Ok(())) => {}
            Ok(Err(AdapterError::StaleFence { .. })) => return Err(SandboxStoreError::Conflict),
            outcome => {
                tracing::debug!(agent_id = %agent.id, operation_id = %teardown.operation_id,
                    timed_out = outcome.is_err(), "Restart rollback is awaiting exact slot clearance");
                return self
                    .retry_restart_teardown(agent, now + started.elapsed())
                    .await;
            }
        }
        let published_at = rfc3339_at(now + started.elapsed());
        let acknowledgement = AgentStopReceipt {
            agent_id: agent.id.clone(),
            workspace_id: agent.workspace_id.clone(),
            runtime: source.stop.runtime.clone(),
            operation_id: teardown.operation_id.clone(),
            originating_fence,
            completed_at: published_at.clone(),
        };
        self.dependencies
            .registry
            .fence(&agent.id, agent.conversation.runtime_generation, fence);
        self.dependencies
            .store
            .publish_agent_restart_teardown(AgentRestartTeardownPublication {
                claimed: agent,
                teardown,
                proof: AgentRestartTeardownProof::Stopped(Box::new(acknowledgement)),
                parents: context.publication_parents(),
                published_at,
            })
            .await
    }

    async fn settle_missing_runtime_restart_teardown(
        &self,
        agent: Agent,
        teardown: AgentRestartTeardown,
        sandbox: &Sandbox,
        now: SystemTime,
        started: tokio::time::Instant,
    ) -> Result<(), SandboxStoreError> {
        let store = &self.dependencies.store;
        let (workspace, worktree) = tokio::try_join!(
            store.get_workspace(&agent.workspace_id),
            store.get_worktree(&agent.worktree_id),
        )?;
        let workspace = workspace.ok_or(SandboxStoreError::NotFound)?;
        let worktree = worktree.ok_or(SandboxStoreError::NotFound)?;
        validate_lineage(&agent, sandbox, &workspace, &worktree)
            .map_err(|_| SandboxStoreError::Conflict)?;
        if teardown
            .acceptance
            .source
            .as_ref()
            .is_none_or(|source| worktree.revision != source.worktree_revision)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let expires = agent
            .work
            .lease
            .as_ref()
            .and_then(|lease| seconds_from_rfc3339(&lease.expires_at))
            .ok_or(SandboxStoreError::Conflict)?;
        let checked_at = seconds_from_rfc3339(&rfc3339_at(now + started.elapsed()))
            .ok_or(SandboxStoreError::Conflict)?;
        if checked_at >= expires {
            return Err(SandboxStoreError::Conflict);
        }
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?;
        let timeout = Duration::from_secs(expires - checked_at).min(self.config.open_timeout);
        let prove_absent = async {
            let Some(storage) = self.dependencies.adapter.home_volumes() else {
                return false;
            };
            if storage.confirm_allocation_absent(&home).await.is_err() {
                return false;
            }
            self.dependencies
                .adapter
                .runtime_inventory()
                .await
                .is_ok_and(|inventory| {
                    inventory
                        .iter()
                        .all(|runtime| runtime.sandbox_id != sandbox.id.as_str())
                })
        };
        if !matches!(tokio::time::timeout(timeout, prove_absent).await, Ok(true)) {
            return self
                .retry_restart_teardown(agent, now + started.elapsed())
                .await;
        }
        tracing::debug!(
            sandbox_id = %sandbox.id,
            agent_id = %agent.id,
            "Provider confirmed retirement allocation absence for restart teardown"
        );
        self.dependencies
            .registry
            .fence(&agent.id, agent.conversation.runtime_generation, fence);
        store
            .publish_agent_restart_teardown(AgentRestartTeardownPublication {
                claimed: agent,
                teardown,
                proof: AgentRestartTeardownProof::MissingRuntime,
                parents: AgentWorkPublicationParents {
                    sandbox_revision: sandbox.revision,
                    workspace_revision: workspace.revision,
                    worktree_revision: worktree.revision,
                    lineage: AgentWorkPublicationLineage::Authorized,
                },
                published_at: rfc3339_at(now + started.elapsed()),
            })
            .await
    }

    async fn retry_restart_teardown(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_failure(
            agent,
            WorkerFailure::retryable(
                "agent_restart_teardown_pending",
                "the original runtime has yet to confirm cleanup of the admitted Agent restart",
            ),
            now,
        )
        .await
    }

    #[cfg(test)]
    pub(super) async fn retry_restart(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_failure(
            agent,
            WorkerFailure::retryable(
                "agent_restart_pending",
                "the admitted Agent restart is awaiting exact runtime confirmation",
            ),
            now,
        )
        .await
    }
}

impl AgentWorker {
    pub(super) async fn run_scoped_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<crate::sandbox::worker::fenced_timeout::Outcome, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::Outcome;
        use cma_am_mongo_primitives::guarded::TransitionOutcome;

        let source = store.scoped_restart_source(agent, lease).await?;
        let context = self
            .context(agent)
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))?;
        let pin = runtime_identity(&source.stop.runtime);
        if context.sandbox.runtime.as_ref().is_none_or(|binding| {
            binding.boot_id.as_deref() != Some(pin.boot_id.as_str())
                || binding.provision_generation != Some(pin.generation)
        }) || context.worktree.revision != source.worktree_revision
            || context
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .and_then(|home| home.identity().ok())
                .as_ref()
                != Some(&pin.home_identity)
        {
            return Ok(Outcome::Superseded);
        }
        match store
            .reserve_scoped_restart_rollback(agent, lease, None)
            .await?
        {
            TransitionOutcome::Applied => {}
            TransitionOutcome::StaleFence => return Ok(Outcome::StaleFence),
            TransitionOutcome::Superseded => return Ok(Outcome::Superseded),
        }
        let authority_fence = lease
            .op_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let request = FencedRequest::new_v4(
            authority_fence,
            StopAgentPayload {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_rollback_stop")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: pin,
                workspace_id: Some(agent.workspace_id.to_string()),
            },
        );
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        let remaining =
            u64::try_from(lease.lease_until_ms.saturating_sub(now_ms)).unwrap_or_default();
        if remaining == 0 {
            return Ok(Outcome::AwaitingQuiescence);
        }
        let reply = match tokio::time::timeout(
            Duration::from_millis(remaining).min(self.config.open_timeout),
            self.dependencies
                .adapter
                .stop_agent(&context.runtime, &request),
        )
        .await
        {
            Ok(Ok(reply)) => reply,
            Ok(Err(AdapterError::StaleFence { .. })) => return Ok(Outcome::StaleFence),
            Ok(Err(error)) => {
                tracing::debug!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    retryable = super::support::adapter_failure(error).is_retryable(),
                    "Restart rollback Stop remains pending"
                );
                return Ok(Outcome::AwaitingQuiescence);
            }
            Err(_) => return Ok(Outcome::AwaitingQuiescence),
        };
        let acknowledgement = DurableAgentControlReceipt::stop(&request, reply).map_err(|_| {
            SandboxStoreError::Unavailable(
                "Restart rollback Stop receipt could not be verified".into(),
            )
        })?;
        let result = store
            .finish_scoped_restart_rollback(
                agent,
                lease,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await?;
        Ok(match result {
            TransitionOutcome::Applied => Outcome::RolledBack,
            TransitionOutcome::StaleFence => Outcome::StaleFence,
            TransitionOutcome::Superseded => Outcome::Superseded,
        })
    }
}
