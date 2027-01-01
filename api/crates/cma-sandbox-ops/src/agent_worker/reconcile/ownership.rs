//! Acquire the original scoped Agent and qualify the owner returned by the coordinator.

use std::sync::Arc;

use layer2_core::{
    AgentId,
    agent_ownership::{AgentPlacementTarget, Authority, OwnershipCoordinator, WorkScope},
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
};

use crate::agent_worker::connection_demand_rules::{connection_demand, ConnectionDemand};
use crate::agent_worker::connection_sweep_owner_rules::{
    connection_sweep_owner_matches, ConnectionSweepOwner,
};

// formal: blocked — Acquire the exact original Agent and Sandbox and refuse a different returned placement, member or protocol. | OwnershipCoordinator | connection_sweep_owner_matches | retained_connection::connection_sweep_acquires_only_the_original_owner
pub async fn acquire_connection_owner(
    coordinator: &OwnershipCoordinator,
    scope: &WorkScope<'_>,
    candidate: &AgentConnectionRecoveryCandidate,
) -> Result<Option<Arc<Authority>>, SandboxStoreError> {
    let placement = AgentPlacementTarget {
        agent_id: candidate.agent_id.clone(),
        sandbox_id: candidate.sandbox_id.clone(),
    };
    let authority = coordinator
        .acquire_target(&placement)
        .await
        .map_err(|_| SandboxStoreError::Conflict)?;
    let Some(authority) = authority else {
        return Ok(None);
    };
    let observed = ConnectionSweepOwner {
        placement: authority
            .placement_target()
            .map(|target| (target.agent_id.as_str(), target.sandbox_id.as_str())),
        member: authority.token.instance_id.as_str(),
        protocol: authority.token.protocol,
    };
    let expected = (
        placement.agent_id.as_str(),
        placement.sandbox_id.as_str(),
        scope.member_instance_id,
        scope.protocol,
    );
    if !connection_sweep_owner_matches(observed, expected) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(authority))
}

// formal: blocked — Invoke the existing demand observation only for the exact idle candidate selected by the rule. | on-demand registry | connection_demand | retained_connection::connection_demand_reads_only_an_admitted_idle_agent
pub fn defer_connection_ownership(
    candidate: &AgentConnectionRecoveryCandidate,
    attached: bool,
    check_eligibility: bool,
    demand: Option<impl FnOnce(&AgentId) -> bool>,
) -> bool {
    match connection_demand(
        attached,
        check_eligibility,
        candidate.recovery_eligible,
        candidate.active_work,
        demand.as_ref().map(|_| None),
    ) {
        ConnectionDemand::Retain => false,
        ConnectionDemand::Skip => true,
        ConnectionDemand::ReadDemand => {
            let read = demand.expect("the rule selects only a configured demand read");
            matches!(
                connection_demand(
                    attached,
                    check_eligibility,
                    candidate.recovery_eligible,
                    candidate.active_work,
                    Some(Some(read(&candidate.agent_id))),
                ),
                ConnectionDemand::Skip
            )
        }
    }
}
