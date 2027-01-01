//! Attach and notify the original prepared Agent roster after its Ready commit.

use std::future::Future;

use layer2_core::{
    agent_ownership::{AgentPlacementTarget, Authority, OwnershipCoordinator},
    sandbox::store::SandboxStoreError,
    AgentId, SandboxId,
};

use super::{
    prepared_connection::PreparedConnectionTarget,
    prepared_placement_rules::prepared_placement_matches,
};

pub trait PreparedReadyPort: Sync {
    fn attach(
        &self,
        authority: &Authority,
        target: &PreparedConnectionTarget,
        sandbox: &SandboxId,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;
    fn wake_agent(&self, agent: &AgentId);
    fn notify_sandbox(&self, sandbox: &SandboxId);
}

// formal: blocked — Run each original target under its exact acquired placement and notify after the last target. | ownership coordinator, provider and Store futures, scheduler wake | prepared_placement_matches | prepared_connection::prepared_ready_wakes_after_confirmed_ownership
pub async fn attach_prepared_ready(
    port: &impl PreparedReadyPort,
    ownership: Option<&OwnershipCoordinator>,
    sandbox: &SandboxId,
    targets: &[PreparedConnectionTarget],
) {
    let Some(coordinator) = ownership else {
        port.notify_sandbox(sandbox);
        return;
    };
    for target in targets {
        let placement = AgentPlacementTarget {
            agent_id: target.agent_id.clone(),
            sandbox_id: sandbox.clone(),
        };
        let authority = match coordinator.acquire_target(&placement).await {
            Ok(Some(authority)) => authority,
            Ok(None) => continue,
            Err(error) => {
                tracing::debug!(
                    agent_id = %target.agent_id,
                    sandbox_id = %sandbox,
                    %error,
                    "Prepared Agent immediate ownership acquisition failed"
                );
                continue;
            }
        };
        if !prepared_placement_matches(
            authority
                .placement_target()
                .map(|p| (p.agent_id.as_str(), p.sandbox_id.as_str())),
            placement.agent_id.as_str(),
            placement.sandbox_id.as_str(),
        ) {
            continue;
        }
        if !authority.is_current() {
            continue;
        }
        match authority
            .run(port.attach(&authority, target, sandbox))
            .await
        {
            Ok(Ok(_)) => port.wake_agent(&target.agent_id),
            Ok(Err(error)) => {
                tracing::debug!(
                    agent_id = %target.agent_id,
                    sandbox_id = %sandbox,
                    %error,
                    "Prepared Agent immediate attach deferred to reconciliation"
                );
            }
            Err(_) => {
                tracing::debug!(
                    agent_id = %target.agent_id,
                    sandbox_id = %sandbox,
                    "Prepared Agent ownership lost during immediate attach"
                );
            }
        }
    }
    port.notify_sandbox(sandbox);
}
