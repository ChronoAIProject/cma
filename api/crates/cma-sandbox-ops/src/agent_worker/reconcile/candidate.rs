//! Reconcile the admitted holder's current connection or its retained receiver.

use layer2_core::{
    agent_ownership::{ScopedCandidate, WorkScope},
    sandbox::{
        agent_capacity_recovery::ports::RecoveryError,
        store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
    },
    AgentId,
};

use super::{ownership::defer_connection_ownership, sweep::ReconcileCounts};
use crate::agent_worker::capacity_reconnect_rules::{
    capacity_reconnect_visit, CapacityReconnectVisit, ReconnectAction,
};

#[async_trait::async_trait]
pub trait ConnectionCandidatePort: Sync {
    fn attached(&self) -> bool;
    fn clear_demand(&self, agent: &AgentId);
    fn demand_configured(&self) -> bool;
    fn demand_requested(&self, agent: &AgentId) -> bool;

    async fn complete_attached_retirement(&self) -> Result<(), SandboxStoreError>;

    async fn maintain(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        counts: &mut ReconcileCounts,
    );

    async fn capacity_reconnect(
        &self,
        agent: &AgentId,
    ) -> Option<Result<ReconnectAction, RecoveryError>>;

    async fn attach_retained(
        &self,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    ) -> Result<bool, SandboxStoreError>;
}

// formal: blocked — Keep the original attached retirement, optionally maintain it, and otherwise recheck the recovery revision before attempting the original retained receiver. | live registry, demand, Store and native provider | connection_demand, capacity_reconnect_visit, retained_recovery_candidate_allowed | retained_connection::connection_candidate_keeps_maintenance_and_retained_recovery_disjoint
pub async fn reconcile_connection_candidate(
    port: &impl ConnectionCandidatePort,
    scope: &WorkScope<'_>,
    candidate: AgentConnectionRecoveryCandidate,
    counts: &mut ReconcileCounts,
    managed_documents: bool,
) -> Result<(), SandboxStoreError> {
    if port.attached() {
        port.clear_demand(&candidate.agent_id);
        port.complete_attached_retirement().await?;
        if managed_documents {
            port.maintain(&candidate, counts).await;
        }
        return Ok(());
    }
    let demand = port
        .demand_configured()
        .then_some(|agent: &AgentId| port.demand_requested(agent));
    if defer_connection_ownership(&candidate, false, true, demand) {
        counts.recovery_deferred += 1;
        return Ok(());
    }
    let capacity = port.capacity_reconnect(&candidate.agent_id).await;
    match capacity {
        None => {}
        Some(Ok(reply)) => match capacity_reconnect_visit(reply, candidate.revision) {
            CapacityReconnectVisit::Attach => {}
            CapacityReconnectVisit::Scheduled => {
                counts.scheduled += 1;
                return Ok(());
            }
            CapacityReconnectVisit::Deferred => {
                counts.recovery_deferred += 1;
                return Ok(());
            }
        },
        Some(Err(error)) => {
            record_capacity_refusal(&candidate.agent_id, error);
            counts.recovery_deferred += 1;
            return Ok(());
        }
    }
    let candidate = ScopedCandidate {
        shard_id: layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
        sandbox_id: candidate.sandbox_id.clone(),
        placement_revision: scope.placement_revision,
        id: candidate,
    };
    if port.attach_retained(&candidate).await? {
        counts.scheduled += 1;
    }
    Ok(())
}

// formal: blocked — Preserve the existing diagnostic for each capacity provider refusal. | RecoveryError and tracing | The actual failure returns through the original observer | retained_connection::connection_candidate_keeps_maintenance_and_retained_recovery_disjoint
fn record_capacity_refusal(agent: &AgentId, error: RecoveryError) {
    match error {
        RecoveryError::InvalidEvidence => {
            tracing::error!(agent_id = %agent, "Agent connection reconciliation refused invalid capacity recovery evidence")
        }
        RecoveryError::Unavailable => {
            tracing::warn!(agent_id = %agent, "Agent connection reconciliation capacity check unavailable")
        }
        error @ (RecoveryError::Disabled
        | RecoveryError::Unauthorized
        | RecoveryError::Conflict
        | RecoveryError::WorkspaceCapacityFull { .. }
        | RecoveryError::Disposition(_)) => {
            tracing::warn!(agent_id = %agent, %error, "Agent connection reconciliation deferred by capacity recovery")
        }
    }
}
