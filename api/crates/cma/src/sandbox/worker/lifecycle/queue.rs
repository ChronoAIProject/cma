use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, QueuedMessageState, Sandbox, SandboxEventKind, SandboxWorkStep};

use super::super::support::WorkerFailure;
use super::super::SandboxWorker;
use super::support::{lifecycle_lease, model_error};

impl SandboxWorker {
    pub(in crate::sandbox) async fn complete_lifecycle_queue_for_test(
        &self,
        sandbox: Sandbox,
        agents: Vec<Agent>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.complete_lifecycle_queue(sandbox, agents, now).await
    }

    async fn complete_lifecycle_queue(
        &self,
        sandbox: Sandbox,
        agents: Vec<Agent>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let stamp = rfc3339_at(now);
        let lease = lifecycle_lease(&sandbox, &self.config.holder)?;
        let mut next = sandbox.clone();
        next.complete_lifecycle_queued_message_delivery(&lease.holder, lease.fence, stamp.clone())
            .map_err(model_error)?;
        let mutations = agents
            .into_iter()
            .filter(|agent| sandbox.restores_agent(agent))
            .map(|current| prune_delivered_queue(current, &stamp))
            .collect::<Result<Vec<_>, _>>()?;
        let completion = self
            .commit_lifecycle_phase(
                &sandbox,
                next,
                mutations,
                SandboxLifecycleAgentScope::RestoreParticipants,
                stamp,
                vec![SandboxEventKind::WorkStepCompleted {
                    step: SandboxWorkStep::RunLifecycleOperation,
                }],
            )
            .await;
        match completion {
            // Reopened agents can publish metadata after the queue snapshot. Retry only
            // this internal commit, under the unchanged parent revision and claim.
            Err(SandboxStoreError::Conflict) => {
                Box::pin(self.retry_queue_settlement(sandbox, now)).await
            }
            outcome => outcome,
        }
    }

    async fn retry_queue_settlement(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        // Reopened agents finish their metadata/lease commits independently.
        // Recheck local state promptly without shortening external failure
        // backoff or the grace period for an ambiguous message dispatch.
        self.handle_lifecycle_failure_after(
            sandbox,
            WorkerFailure::waiting("lifecycle queued messages still require settlement"),
            now,
            self.config.retry_delay.min(Duration::from_secs(5)),
        )
        .await
    }
}

fn prune_delivered_queue(
    current: Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, SandboxStoreError> {
    if current
        .conversation
        .queued_messages
        .iter()
        .any(|message| message.state != QueuedMessageState::Delivered)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut agent = current.clone();
    agent.conversation.queued_messages.clear();
    agent.revision = agent
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    agent.updated_at = at.into();
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs: Vec::new(),
    })
}
