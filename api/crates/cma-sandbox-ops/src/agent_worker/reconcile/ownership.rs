//! Acquire the original scoped Agent and qualify the owner returned by the coordinator.

use std::{future::Future, sync::Arc};
use tokio::time::Instant;
use super::sweep::ReconcileCounts;
use crate::agent_worker::connection_custody_rules::{connection_custody_route, ConnectionCustody};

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

/// Qualify the current page's candidate before entering retained work.
// formal: blocked — Check the installed coordinator, take the original local hint, and read the park only when both ownership dispositions permit it. | registry, coordinator, Store and deadlines | connection_custody_route, connection_sweep_owner_matches | retained_connection::connection_custody_keeps_original_before_park
pub async fn qualify_connection_custody(
    coordinator: Option<&OwnershipCoordinator>,
    scope: &WorkScope<'_>,
    candidate: &AgentConnectionRecoveryCandidate,
    counts: &mut ReconcileCounts,
    foreign_deadline: Option<Instant>,
    should_skip: impl FnOnce() -> bool,
    read_park: impl Future<Output = Result<bool, SandboxStoreError>>,
) -> Result<Option<Arc<Authority>>, SandboxStoreError> {
    let coordinator = coordinator.ok_or(SandboxStoreError::Conflict)?;
    match connection_custody_route(should_skip(), foreign_deadline, None) {
        ConnectionCustody::Skip => {
            counts.ownership_skipped += 1;
            counts.recovery_deferred += 1;
            return Ok(None);
        }
        ConnectionCustody::Foreign(deadline) => {
            counts.foreign_ownership_deferred += 1;
            counts.earliest_foreign_deadline = Some(counts.earliest_foreign_deadline
                .map_or(deadline, |earliest| earliest.min(deadline)));
            return Ok(None);
        }
        ConnectionCustody::ReadPark => {}
        ConnectionCustody::Parked | ConnectionCustody::Acquire => unreachable!("park is unobserved"),
    }
    if let ConnectionCustody::Parked = connection_custody_route::<Instant>(false, None, Some(read_park.await?)) {
        counts.ownership_skipped += 1;
        return Ok(None);
    }
    counts.ownership_attempted += 1;
    acquire_connection_owner(coordinator, scope, candidate).await
}
