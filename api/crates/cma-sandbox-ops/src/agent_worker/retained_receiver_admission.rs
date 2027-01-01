//! Qualify the original routed receiver before retained connection work.

use std::{future::Future, sync::Arc};

use layer2_core::{
    agent_ownership::{
        execution_authority, AgentPlacementTarget, Authority, OwnershipCoordinator,
        ScopedCandidate, WorkScope,
    },
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
};

use super::retained_connection_rules::{
    retained_recovery_candidate_allowed, retained_recovery_receiver_matches, RecoveryPlacement,
    RecoveryReceiver,
};

// formal: blocked — Return the first refusal before the Store park read or the live owner observation. | Store future and current ownership coordinator | retained_recovery_candidate_allowed, retained_recovery_receiver_matches | retained_connection::retained_receiver_qualifies_before_polling_the_park
pub async fn qualify_retained_receiver(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    coordinator: Option<&OwnershipCoordinator>,
    is_parked: impl Future<Output = Result<bool, SandboxStoreError>>,
) -> Result<Option<Arc<Authority>>, SandboxStoreError> {
    let observed = &candidate.id;
    if !retained_recovery_candidate_allowed(
        scope.accepts(candidate),
        observed.sandbox_id.as_str(),
        candidate.sandbox_id.as_str(),
        observed.recovery_eligible,
    ) {
        return Ok(None);
    }
    if is_parked.await? {
        return Ok(None);
    }
    let placement = AgentPlacementTarget {
        agent_id: observed.agent_id.clone(),
        sandbox_id: candidate.sandbox_id.clone(),
    };
    // The routed sweep may already hold custody for the exact placement.
    let authority = match execution_authority() {
        Some(authority) => authority,
        None => {
            let coordinator = coordinator.ok_or(SandboxStoreError::Conflict)?;
            let Some(authority) = coordinator
                .acquire_target(&placement)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            else {
                return Ok(None);
            };
            authority
        }
    };
    if !retained_recovery_receiver_matches(
        authority
            .placement_target()
            .map(|target| RecoveryPlacement {
                agent: target.agent_id.as_str(),
                sandbox: target.sandbox_id.as_str(),
            }),
        placement.sandbox_id.as_str(),
        RecoveryReceiver {
            agent: authority.token.agent_id.as_str(),
            member: &authority.token.instance_id,
            protocol: authority.token.protocol,
        },
        RecoveryReceiver {
            agent: observed.agent_id.as_str(),
            member: scope.member_instance_id,
            protocol: scope.protocol,
        },
    ) {
        return Err(SandboxStoreError::InvalidTransaction(
            "Agent recovery receiver has different placement",
        ));
    }
    if !authority.is_current() {
        return Ok(None);
    }
    Ok(Some(authority))
}
