//! Reconcile the exact Open on the runtime named by the admitted restart.
use std::time::{Duration, SystemTime};

use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::{
            missing_runtime_restart_teardown_is_eligible, AgentRestartTeardown,
            AgentRestartTeardownProof, AgentRestartTeardownPublication,
            AgentWorkPublicationLineage, AgentWorkPublicationParents, SandboxStoreError,
        },
        Agent, Sandbox,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::wire::AgentRestartFence;

use super::{
    support::{claimed_fence, validate_lineage, WorkerFailure},
    AgentWorker,
};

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
        if self.config.native_retirement_finality_enabled
            && missing_runtime_restart_teardown_is_eligible(
                &agent,
                &sandbox,
                &teardown.acceptance.source.runtime,
            )
        {
            return self
                .settle_missing_runtime_restart_teardown(agent, teardown, &sandbox, now, started)
                .await;
        }
        let context = match self.context_with_parent(&agent, Some(sandbox)).await {
            Ok(context) => context,
            Err(_) => {
                return self
                    .retry_restart_teardown(agent, now + started.elapsed())
                    .await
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
        let Some(native) = self.dependencies.adapter.runtime_recovery() else {
            return self
                .retry_restart_teardown(agent, now + started.elapsed())
                .await;
        };
        let prove = async {
            let mut request = teardown.fence(fence, context.worktree.path.clone(), false);
            if native
                .fence_agent_restart(&context.runtime, &request)
                .await
                .is_err()
            {
                request = teardown.fence(fence, context.worktree.path.clone(), true);
                native
                    .fence_agent_restart(&context.runtime, &request)
                    .await?;
            }
            Ok::<AgentRestartFence, layer3_adapter::AdapterError>(request)
        };
        let timeout = Duration::from_secs(expires - sent_at).min(self.config.open_timeout);
        let Ok(Ok(acknowledgement)) = tokio::time::timeout(timeout, prove).await else {
            return self
                .retry_restart_teardown(agent, now + started.elapsed())
                .await;
        };
        self.dependencies
            .registry
            .fence(&agent.id, agent.conversation.runtime_generation, fence);
        self.dependencies
            .store
            .publish_agent_restart_teardown(AgentRestartTeardownPublication {
                claimed: agent,
                teardown,
                proof: AgentRestartTeardownProof::RuntimeFence(Box::new(acknowledgement)),
                parents: context.publication_parents(),
                published_at: rfc3339_at(now + started.elapsed()),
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
        if worktree.revision != teardown.acceptance.source.worktree_revision {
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
                proof: AgentRestartTeardownProof::MissingNativeRuntime,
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
}
