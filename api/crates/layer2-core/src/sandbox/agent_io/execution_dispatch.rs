use cma_conversation_domain::dispatch_evidence::{
    dispatch_is_open, dispatch_turn_is_current, holds_fenced_operation, holds_first_dispatch,
    DispatchMark,
};
use layer3_adapter::{AdapterError, ConversationInputGuard};

use crate::sandbox::{Agent, AgentOperationDelivery, AgentRuntimeTarget, SandboxStatus};

use super::CommandExecutionAuthorization;

/// Whether the Agent still holds the fenced operation of this turn.
fn holds_dispatch(agent: &Agent, target: &AgentRuntimeTarget, expected: DispatchMark) -> bool {
    let conversation = &agent.conversation;
    let same_conversation = agent.id == target.agent_id
        && conversation.conversation_id.as_ref() == Some(&target.conversation_id);
    let operation = conversation.operation.as_ref();
    let held = operation.map(|operation| DispatchMark {
        operation: operation.sequence,
        turn: operation.turn_sequence,
        generation: operation.runtime_generation,
    });
    let fenced = operation
        .is_some_and(|operation| operation.state == AgentOperationDelivery::DispatchFenced);
    dispatch_turn_is_current(
        expected,
        conversation.active_turn,
        conversation.runtime_generation,
        same_conversation,
    ) && holds_fenced_operation(expected, held, fenced)
}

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
        let expected = DispatchMark {
            operation: self.operation_sequence,
            turn: self.turn_sequence,
            generation: self.target.runtime_generation,
        };
        let open = dispatch_is_open(
            agent.status.is_live(),
            agent.requested_stop_reason.is_some(),
            parent.status == SandboxStatus::Active,
            parent.lifecycle.checkpoint_capture.is_some(),
        );
        if !open || !holds_dispatch(agent, &self.target, expected) {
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
        let expected = DispatchMark {
            operation: self.operation_sequence,
            turn: self.turn_sequence,
            generation: self.target.runtime_generation,
        };
        let first = agent
            .conversation
            .first_message
            .as_ref()
            .map(|first| (first.fence_sequence, first.turn_sequence));
        if !holds_first_dispatch(expected, first) || !holds_dispatch(agent, &self.target, expected)
        {
            return Err(refused());
        }
        Ok(())
    }
}
