use super::*;
#[cfg(test)]
use cma_conversation_service::missing_recovery::candidate_fields;
use cma_conversation_service::{
    handoff_recovery::recovery_response,
    live_recovery_selection::{unresolved_receiver, ReceiverObservation},
    missing_recovery::{self, CapacityObservation, MissingRecoveryPort},
};

impl LiveAgentRegistry {
    pub(in crate::sandbox::live_agents) async fn recover_unresolved(
        &self,
        target: &AgentRuntimeTarget,
    ) {
        // Only the current execution owner may route recovery for this command.
        if recovery_response(self.attachment_owner(&target.agent_id))
            .flatten()
            .is_none()
        {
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
fn receiver_observation(target: &AgentRuntimeTarget, entry: &RegistryEntry) -> ReceiverObservation {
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

impl DurableAgentConnectionLossHandler {
    pub(super) async fn schedule_missing(
        &self,
        target: &AgentRuntimeTarget,
        registry: &LiveAgentRegistry,
    ) -> MissingRecovery {
        missing_recovery::schedule_missing(
            self.store.as_ref(),
            &LiveMissingRecovery {
                registry,
                handler: self,
            },
            target,
        )
        .await
    }
}

struct LiveMissingRecovery<'a> {
    registry: &'a LiveAgentRegistry,
    handler: &'a DurableAgentConnectionLossHandler,
}

#[async_trait::async_trait]
impl MissingRecoveryPort for LiveMissingRecovery<'_> {
    fn unresolved_reason(&self, target: &AgentRuntimeTarget) -> Option<&'static str> {
        self.registry.unresolved_reason(target)
    }

    fn record_missing_attachment(&self, target: &AgentRuntimeTarget, reason: &'static str) {
        tracing::info!(agent_id = %target.agent_id, reason,
            "Claimed command attachment unavailable");
    }

    async fn route_capacity(&self, agent: &AgentId) -> Option<CapacityObservation> {
        let recovery = self.handler.capacity_restart.get()?;
        Some(match recovery.route(agent).await {
            Ok(ReconnectAction::Ordinary { expected_revision }) => {
                CapacityObservation::Ordinary { expected_revision }
            }
            Ok(ReconnectAction::Recovered) => CapacityObservation::Recovered,
            Ok(ReconnectAction::Deferred) => CapacityObservation::Deferred,
            Err(RecoveryError::InvalidEvidence) => {
                tracing::error!(
                    agent_id = %agent,
                    "Claimed command attachment recovery refused invalid capacity recovery evidence"
                );
                CapacityObservation::InvalidEvidence
            }
            Err(RecoveryError::Unavailable) => {
                tracing::warn!(
                    agent_id = %agent,
                    "Claimed command attachment recovery capacity check unavailable"
                );
                CapacityObservation::Unavailable
            }
            Err(error) => {
                tracing::warn!(
                    agent_id = %agent,
                    %error,
                    "Claimed command attachment recovery deferred by capacity recovery"
                );
                CapacityObservation::Deferred
            }
        })
    }
}

#[cfg(test)]
#[path = "missing/missing_tests.rs"]
mod missing_tests;
