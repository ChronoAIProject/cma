use super::super::support::{cleanup_failure, validate_lineage};
use super::AgentWorker;
use layer2_core::sandbox::store::{
    AgentWorkPublication, AgentWorkPublicationLineage, AgentWorkPublicationParents,
    SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentWorkStep, Sandbox};
use layer3_adapter::AdapterError;
use std::time::SystemTime;

impl AgentWorker {
    pub(super) async fn close_missing_runtime(
        &self,
        agent: Agent,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let store = &self.dependencies.store;
        let (workspace, worktree) = tokio::try_join!(
            store.get_workspace(&agent.workspace_id),
            store.get_worktree(&agent.worktree_id),
        )?;
        let workspace = workspace.ok_or(SandboxStoreError::NotFound)?;
        let worktree = worktree.ok_or(SandboxStoreError::NotFound)?;
        validate_lineage(&agent, sandbox, &workspace, &worktree)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?;
        let absence = match self.dependencies.adapter.home_volumes() {
            Some(storage) => storage.confirm_allocation_absent(&home).await,
            None => Err(AdapterError::Unavailable(
                "home allocation authority is unavailable".into(),
            )),
        };
        let completed_at = now + started.elapsed();
        let parents = AgentWorkPublicationParents {
            sandbox_revision: sandbox.revision,
            workspace_revision: workspace.revision,
            worktree_revision: worktree.revision,
            lineage: AgentWorkPublicationLineage::Authorized,
        };
        let mutation = match absence {
            Ok(()) => {
                tracing::debug!(sandbox_id = %sandbox.id, agent_id = %agent.id,
                    "Provider confirmed retirement allocation absence");
                self.progress_mutation(
                    agent,
                    AgentWorkStep::PublishStopped,
                    completed_at,
                    None,
                    Vec::new(),
                    None,
                    None,
                )?
            }
            Err(error) => {
                // A refusal observed before operator resume must not park the
                // child again. The same parent fence guards either outcome.
                self.fenced_retry_proposal(agent, cleanup_failure(error), completed_at)?
            }
        };
        match store.try_publish_agent_work(mutation, parents).await? {
            AgentWorkPublication::Published => Ok(()),
            AgentWorkPublication::KnownAborted => Err(SandboxStoreError::Conflict),
        }
    }
}
