use super::*;
use cma_conversation_service::live_recovery_selection::{
    reconnect_target_matches, retained_recovery_candidate, unresolved_receiver, ReceiverObservation,
    RecoveryCandidateFields,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

impl LiveAgentRegistry {
    pub(in crate::sandbox::live_agents) async fn recover_unresolved(
        &self,
        target: &AgentRuntimeTarget,
    ) {
        // Only the current execution owner may route recovery for this command.
        if !matches!(self.attachment_owner(&target.agent_id), Ok(Some(_))) {
            tracing::info!(agent_id = %target.agent_id, reason = "owner_mismatch",
                "Claimed command attachment recovery deferred");
            return;
        }
        if self.unresolved_reason(target).is_none() {
            return;
        }
        #[cfg(test)]
        {
            let pause = self.before_missing_attachment.lock().unwrap().take();
            if let Some((observed, resume)) = pause {
                let _ = observed.send(());
                let _ = resume.await;
            }
        }
        if let Some(handler) = self.loss_handler.get() {
            handler.missing_attachment(target, self).await;
        }
    }

    fn unresolved_reason(&self, target: &AgentRuntimeTarget) -> Option<&'static str> {
        let state = self.lock();
        let observed = match state.entries.get(&target.agent_id) {
            None => ReceiverObservation::Absent {
                staged: state.staged.contains_key(&target.agent_id),
            },
            Some(entry) => receiver_observation(target, entry),
        };
        unresolved_receiver(observed)
    }
}

// formal: core — Bind the current target before observing the manager or sender. | live_recovery_selection::reconnect_target_matches
fn receiver_observation(
    target: &AgentRuntimeTarget,
    entry: &RegistryEntry,
) -> ReceiverObservation {
    if !reconnect_target_matches(
        (&target.conversation_id, target.runtime_generation),
        (&entry.conversation_id, entry.runtime_generation),
    ) {
        return ReceiverObservation::StaleTarget;
    }
    if entry
        .manager_authority
        .as_ref()
        .is_some_and(|owner| !owner.is_current())
    {
        return ReceiverObservation::StaleOwner;
    }
    ReceiverObservation::Retained {
        published: entry.published,
        sender_open: entry.published && entry.input.sender().is_some(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MissingRecovery {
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

impl DurableAgentConnectionLossHandler {
    pub(super) async fn schedule_missing(
        &self,
        target: &AgentRuntimeTarget,
        registry: &LiveAgentRegistry,
    ) -> MissingRecovery {
        use MissingRecovery::*;
        let current = match self.store.get_agent(&target.agent_id).await {
            Ok(Some(agent)) => agent,
            Ok(None) => return Superseded,
            Err(_) => return StoreUnavailable,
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
        // Recovery may already have published the receiver during the store read.
        let Some(reason) = registry.unresolved_reason(target) else {
            return Attached;
        };
        tracing::info!(agent_id = %target.agent_id, reason,
            "Claimed command attachment unavailable");
        match self.store.agent_inspection_parked(&target.agent_id).await {
            Ok(true) => return InspectionParked,
            Ok(false) => {}
            Err(_) => return StoreUnavailable,
        }
        if !candidate.recovery_eligible {
            return NotEligible;
        }
        if let Some(recovery) = self.capacity_restart.get() {
            match recovery.route(&candidate.agent_id).await {
                Ok(ReconnectAction::Ordinary { expected_revision })
                    if expected_revision == candidate.revision => {}
                Ok(ReconnectAction::Ordinary { .. }) => return Superseded,
                Ok(ReconnectAction::Recovered) => return AlreadyScheduled,
                Ok(ReconnectAction::Deferred) => return CapacityDeferred,
                Err(RecoveryError::InvalidEvidence) => {
                    tracing::error!(
                        agent_id = %candidate.agent_id,
                        "Claimed command attachment recovery refused invalid capacity recovery evidence"
                    );
                    return CapacityInvalidEvidence;
                }
                Err(RecoveryError::Unavailable) => {
                    tracing::warn!(
                        agent_id = %candidate.agent_id,
                        "Claimed command attachment recovery capacity check unavailable"
                    );
                    return CapacityUnavailable;
                }
                Err(error) => {
                    tracing::warn!(
                        agent_id = %candidate.agent_id,
                        %error,
                        "Claimed command attachment recovery deferred by capacity recovery"
                    );
                    return CapacityDeferred;
                }
            }
        }
        // The scoped Agent worker reconciles the retained receiver. Reread
        // the durable candidate in case routing raced a lifecycle change.
        let current = match self.store.get_agent(&target.agent_id).await {
            Ok(Some(agent)) => agent,
            Ok(None) => return Superseded,
            Err(_) => return StoreUnavailable,
        };
        let observed = AgentConnectionRecoveryCandidate::from_agent(&current);
        if !retained_recovery_candidate(
            candidate_fields(&candidate),
            observed.as_ref().map(candidate_fields),
        ) {
            return Superseded;
        }
        if registry.unresolved_reason(target).is_none() {
            return Attached;
        }
        ReconciliationPending
    }
}

// formal: no decision — Borrow each field of the original recovery candidate.
fn candidate_fields(candidate: &AgentConnectionRecoveryCandidate) -> RecoveryCandidateFields<'_> {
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

#[cfg(test)]
mod missing_tests;
