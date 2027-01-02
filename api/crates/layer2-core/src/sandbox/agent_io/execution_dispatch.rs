use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_send_allowed, ObservedOperation, TurnDispatch, TurnSnapshot,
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
    async fn check(&self) -> layer3_adapter::Result<()> {
        let refused =
            || AdapterError::Rejected("command execution authority is no longer current".into());
        let snapshot = self.authority.current_snapshot().await.map_err(|error| {
            use crate::resource_access::{
                AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
            };
            if self.authority.continuation_envelope().is_some()
                && matches!(
                    error,
                    ResourceAccessError::Store(ResourceAccessStoreError::Unavailable)
                        | ResourceAccessError::Membership(MembershipError::Unavailable)
                        | ResourceAccessError::Access(AccessError::RevalidationRequired)
                )
            {
                AdapterError::InputAuthorityUnavailable(
                    "fresh input authority could not be verified".into(),
                )
            } else {
                refused()
            }
        })?;
        let agent = snapshot.lineage.agent.as_ref().ok_or_else(refused)?;
        let parent = &snapshot.lineage.sandbox;
        let dispatch = TurnDispatch {
            agent: self.target.agent_id.as_str(),
            conversation: &self.target.conversation_id,
            generation: self.target.runtime_generation,
            turn: self.turn_sequence,
            operation: self.operation_sequence,
        };
        let current =
            TurnSnapshot {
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
        if !turn_send_allowed(dispatch, current) {
            return Err(refused());
        }
        self.authority
            .fence()
            .require_current()
            .map_err(|_| refused())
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
