use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_input_guard, turn_send_allowed, InputObservation, InputStep, ObservedOperation, TurnDispatch, TurnSnapshot,
};
use layer3_adapter::{AdapterError, ConversationInputGuard};

use crate::sandbox::{AgentOperationDelivery, AgentRuntimeTarget, SandboxStatus};

use super::CommandExecutionAuthorization;

pub(in crate::sandbox) struct CommandDispatchGuard {
    pub authority: CommandExecutionAuthorization,
    pub target: AgentRuntimeTarget,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
}

#[async_trait::async_trait]
impl ConversationInputGuard for CommandDispatchGuard {
    // formal: blocked — Read the current input authority and apply its last fence before sending. | Async permission snapshot | turn_input_guard selects the response from each observation. | sandbox::agent_reads_tests::command_admission_tests::execution::revocation_during_runtime_lookup_fences_binding_and_final_writer
    async fn check(&self) -> layer3_adapter::Result<()> {
        let refused =
            || AdapterError::Rejected("command execution authority is no longer current".into());
        let dispatch = TurnDispatch {
            agent: self.target.agent_id.as_str(),
            conversation: &self.target.conversation_id,
            generation: self.target.runtime_generation,
            turn: self.turn_sequence,
            operation: self.operation_sequence,
        };
        let snapshot = self.authority.current_snapshot().await.map_err(|error| {
            use crate::resource_access::{
                AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
            };
            let observation = InputObservation::Failure {
                continuation: self.authority.continuation_envelope().is_some(),
                unavailable: matches!(
                    error,
                    ResourceAccessError::Store(ResourceAccessStoreError::Unavailable)
                        | ResourceAccessError::Membership(MembershipError::Unavailable)
                        | ResourceAccessError::Access(AccessError::RevalidationRequired)
                ),
            };
            if turn_input_guard(observation) == InputStep::Unavailable {
                AdapterError::InputAuthorityUnavailable(
                    "fresh input authority could not be verified".into(),
                )
            } else {
                refused()
            }
        })?;
        let parent = &snapshot.lineage.sandbox;
        let current = snapshot.lineage.agent.as_ref().map(|agent| {
            let observed = TurnSnapshot {
                agent: agent.id.as_str(),
                conversation: agent.conversation.conversation_id.as_deref(),
                generation: agent.conversation.runtime_generation,
                turn: agent.conversation.active_turn,
                stop_requested: agent.requested_stop_reason.is_some(),
                agent_live: agent.status.is_live(),
                capturing: parent.lifecycle.checkpoint_capture.is_some(),
                parent_active: parent.status == SandboxStatus::Active,
                operation: agent.conversation.operation.as_ref().map(|operation| {
                    ObservedOperation {
                        sequence: operation.sequence,
                        turn: operation.turn_sequence,
                        generation: operation.runtime_generation,
                        dispatch_fenced: operation.state == AgentOperationDelivery::DispatchFenced,
                    }
                }),
            };
            turn_send_allowed(dispatch, observed)
        });
        if turn_input_guard(InputObservation::Snapshot(current)) != InputStep::CheckFence {
            return Err(refused());
        }
        let current = self.authority.fence().require_current().is_ok();
        (turn_input_guard(InputObservation::Fence(current)) == InputStep::Send)
            .then_some(())
            .ok_or_else(refused)
    }
}

pub(in crate::sandbox) struct TriggerDispatchGuard {
    pub authority: super::TriggerExecutionAuthorization,
    pub target: AgentRuntimeTarget,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
}

#[async_trait::async_trait]
impl ConversationInputGuard for TriggerDispatchGuard {
    async fn check(&self) -> layer3_adapter::Result<()> {
        let refused = || {
            AdapterError::Rejected("Trigger first-message authority is no longer current".into())
        };
        let proof = self
            .authority
            .current_proof()
            .await
            .map_err(|_| refused())?;
        let agent = proof.agent();
        if agent.id != self.target.agent_id
            || agent.conversation.conversation_id.as_ref() != Some(&self.target.conversation_id)
            || agent.conversation.runtime_generation != Some(self.target.runtime_generation)
            || agent.conversation.active_turn != Some(self.turn_sequence)
            || agent
                .conversation
                .first_message
                .as_ref()
                .is_none_or(|first| {
                    first.fence_sequence != self.operation_sequence
                        || first.turn_sequence != Some(self.turn_sequence)
                })
            || agent
                .conversation
                .operation
                .as_ref()
                .is_none_or(|operation| {
                    operation.sequence != self.operation_sequence
                        || operation.turn_sequence != self.turn_sequence
                        || operation.runtime_generation != self.target.runtime_generation
                        || operation.state != AgentOperationDelivery::DispatchFenced
                })
        {
            return Err(refused());
        }
        Ok(())
    }
}
