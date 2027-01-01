use super::super::InputStatus;
use super::*;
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

    // formal: blocked — Astra, Layer 3 input lifecycle. Render the exact usable-input refusal for the current recovery owner. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    fn unresolved_reason(&self, target: &AgentRuntimeTarget) -> Option<&'static str> {
        let owner = layer2_core::agent_ownership::execution_authority();
        Some(
            match self.input_status(target, owner.as_ref().map(|owner| &owner.token), None) {
                InputStatus::WrongGeneration | InputStatus::WrongConversation => "stale_target",
                InputStatus::WrongOwner
                | InputStatus::CheckOwner
                | InputStatus::ExpiredOwner
                | InputStatus::WrongFence
                | InputStatus::ClosedAtWrongFence
                | InputStatus::ClosedAtOlderFence => "stale_owner",
                InputStatus::Unpublished => "unpublished",
                InputStatus::RecorderEnded | InputStatus::Missing => "missing_receiver",
                InputStatus::SenderClosed => "closed_sender",
                InputStatus::Usable => return None,
            },
        )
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
        if candidate.conversation_id != target.conversation_id
            || candidate.runtime_generation != target.runtime_generation
        {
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
        if AgentConnectionRecoveryCandidate::from_agent(&current).as_ref() != Some(&candidate) {
            return Superseded;
        }
        if registry.unresolved_reason(target).is_none() {
            return Attached;
        }
        ReconciliationPending
    }
}

#[cfg(test)]
mod missing_tests;
