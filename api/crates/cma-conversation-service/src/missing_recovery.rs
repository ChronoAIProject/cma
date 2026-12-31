//! Recovery admission for a claimed command whose receiver is not attached.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("missing_recovery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingRecovery {
    Attached,
    ReconciliationPending,
    AlreadyScheduled,
    Superseded,
    NotEligible,
    InspectionParked,
    CapacityDeferred,
    CapacityInvalidEvidence,
    CapacityUnavailable,
    StoreUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CapacityObservation {
    Ordinary { expected_revision: u64 },
    Recovered,
    Deferred,
    InvalidEvidence,
    Unavailable,
}

// Rule — A successful store read preserves the exact Agent. Absence supersedes recovery and a failed read remains unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_rule(&observed, &result)))]
pub fn recovery_agent<T, E>(observed: Result<Option<T>, E>) -> Result<T, MissingRecovery> {
    match observed {
        Ok(Some(agent)) => Ok(agent),
        Ok(None) => Err(MissingRecovery::Superseded),
        Err(_) => Err(MissingRecovery::StoreUnavailable),
    }
}

// Rule — An unavailable inspection read or a recorded park takes precedence over eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_after_inspection_rule(&inspection, eligible, result)))]
pub fn recovery_after_inspection<E>(
    inspection: Result<bool, E>,
    eligible: bool,
) -> Result<(), MissingRecovery> {
    match inspection {
        Err(_) => Err(MissingRecovery::StoreUnavailable),
        Ok(true) => Err(MissingRecovery::InspectionParked),
        Ok(false) if !eligible => Err(MissingRecovery::NotEligible),
        Ok(false) => Ok(()),
    }
}

// Rule — Capacity permits the second read only when unconfigured or ordinary with the exact original revision.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures recovery_after_capacity_rule(revision, observed, outcome)))]
pub fn recovery_after_capacity(
    revision: u64,
    observed: Option<CapacityObservation>,
) -> Result<(), MissingRecovery> {
    match observed {
        None => Ok(()),
        Some(CapacityObservation::Ordinary { expected_revision })
            if expected_revision == revision =>
        {
            Ok(())
        }
        Some(CapacityObservation::Ordinary { .. }) => Err(MissingRecovery::Superseded),
        Some(CapacityObservation::Recovered) => Err(MissingRecovery::AlreadyScheduled),
        Some(CapacityObservation::Deferred) => Err(MissingRecovery::CapacityDeferred),
        Some(CapacityObservation::InvalidEvidence) => Err(MissingRecovery::CapacityInvalidEvidence),
        Some(CapacityObservation::Unavailable) => Err(MissingRecovery::CapacityUnavailable),
    }
}

// Rule — Only a pending reconciliation requests demand for a missing receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures reconciliation_pending_rule(observed, pending)))]
pub fn reconciliation_pending(observed: MissingRecovery) -> bool {
    matches!(observed, MissingRecovery::ReconciliationPending)
}

use crate::live_recovery_selection::{
    reconnect_target_matches, retained_recovery_candidate, RecoveryCandidateFields,
};
use layer2_core::{
    sandbox::{
        store::{AgentConnectionRecoveryCandidate, AgentLifecycleStore},
        AgentRuntimeTarget,
    },
    AgentId,
};

/// Supplies the local registry observation and existing capacity provider.
#[async_trait::async_trait]
pub trait MissingRecoveryPort: Sync {
    fn unresolved_reason(&self, target: &AgentRuntimeTarget) -> Option<&'static str>;
    fn record_missing_attachment(&self, target: &AgentRuntimeTarget, reason: &'static str);
    async fn route_capacity(&self, agent: &AgentId) -> Option<CapacityObservation>;
}

/// Decide whether a claimed command is still waiting for attachment reconciliation.
// formal: core — Apply the checked reads and require the complete retained candidate before the final registry observation. | live_recovery_selection::retained_recovery_candidate
pub async fn schedule_missing(
    store: &dyn AgentLifecycleStore,
    port: &impl MissingRecoveryPort,
    target: &AgentRuntimeTarget,
) -> MissingRecovery {
    use MissingRecovery::*;
    let current = match recovery_agent(store.get_agent(&target.agent_id).await) {
        Ok(agent) => agent,
        Err(outcome) => return outcome,
    };
    let Some(candidate) = AgentConnectionRecoveryCandidate::from_agent(&current) else {
        return NotEligible;
    };
    if !reconnect_target_matches(
        (&target.conversation_id, target.runtime_generation),
        (&candidate.conversation_id, candidate.runtime_generation),
    ) {
        return Superseded;
    }
    let Some(reason) = port.unresolved_reason(target) else {
        return Attached;
    };
    port.record_missing_attachment(target, reason);
    let inspection = store.agent_inspection_parked(&target.agent_id).await;
    if let Err(outcome) = recovery_after_inspection(inspection, candidate.recovery_eligible) {
        return outcome;
    }
    let capacity = port.route_capacity(&candidate.agent_id).await;
    if let Err(outcome) = recovery_after_capacity(candidate.revision, capacity) {
        return outcome;
    }

    let current = match recovery_agent(store.get_agent(&target.agent_id).await) {
        Ok(agent) => agent,
        Err(outcome) => return outcome,
    };
    let observed = AgentConnectionRecoveryCandidate::from_agent(&current);
    if !retained_recovery_candidate(
        candidate_fields(&candidate),
        observed.as_ref().map(candidate_fields),
    ) {
        return Superseded;
    }
    if port.unresolved_reason(target).is_none() {
        return Attached;
    }
    ReconciliationPending
}

// formal: no decision — Borrow every field of the original store recovery candidate.
pub fn candidate_fields(
    candidate: &AgentConnectionRecoveryCandidate,
) -> RecoveryCandidateFields<'_> {
    let AgentConnectionRecoveryCandidate {
        agent_id,
        sandbox_id,
        conversation_id,
        runtime_generation,
        revision,
        recovery_eligible,
        active_work,
        managed_guidance_revision,
        managed_context_eligible,
    } = candidate;
    RecoveryCandidateFields {
        agent: agent_id.as_str(),
        sandbox: sandbox_id.as_str(),
        conversation: conversation_id,
        generation: *runtime_generation,
        revision: *revision,
        eligible: *recovery_eligible,
        active_work: *active_work,
        guidance_revision: *managed_guidance_revision,
        context_eligible: *managed_context_eligible,
    }
}
