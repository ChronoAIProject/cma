use super::{
    first_message_progress, monotonic_usage, monotonic_usage_totals, operation_progress, Agent,
    AgentOperationKind, AgentStatus,
};

impl Agent {
    pub(in crate::sandbox::agent_io) fn same_turn_progress(&self, current: &Agent) -> bool {
        self.revision < current.revision
            && self.conversation.conversation_id.is_some()
            && self.conversation.runtime_generation.is_some()
            && self.conversation.active_turn.is_some()
            && self.conversation.active_turn == current.conversation.active_turn
            && current.conversation.last_seq > self.conversation.last_seq
            && normalize_retained_progress(self, current, None) == *self
    }
}

pub(super) fn normalize_retained_progress(
    agent: &Agent,
    updated_agent: &Agent,
    control: Option<AgentOperationKind>,
) -> Agent {
    let mut comparable_agent = updated_agent.clone();
    comparable_agent.revision = agent.revision;
    comparable_agent.updated_at.clone_from(&agent.updated_at);
    comparable_agent.title.clone_from(&agent.title);
    let (conversation, updated) = (&agent.conversation, &updated_agent.conversation);
    let metadata_changed = updated.observations.metadata != conversation.observations.metadata;
    if conversation.last_seq <= updated.last_seq && metadata_changed {
        comparable_agent
            .conversation
            .observations
            .metadata
            .clone_from(&conversation.observations.metadata);
    }
    if conversation.active_turn == updated.active_turn && conversation.last_seq <= updated.last_seq
    {
        let usage_advanced =
            conversation.last_seq < updated.last_seq && monotonic_usage(conversation, updated);
        let operation_advanced = conversation.last_seq < updated.last_seq
            && operation_progress(conversation, updated, false);
        let first_message_advanced = conversation.first_message != updated.first_message
            && first_message_progress(conversation, updated, false);
        if conversation.active_turn.is_some()
            || usage_advanced
            || metadata_changed
            || operation_advanced
            || first_message_advanced
        {
            comparable_agent.conversation.last_seq = conversation.last_seq;
        }
        if conversation.active_turn.is_some() {
            comparable_agent
                .conversation
                .turn_timeout
                .clone_from(&conversation.turn_timeout);
        }
        if usage_advanced {
            comparable_agent
                .conversation
                .observations
                .usage
                .clone_from(&conversation.observations.usage);
        }
        if operation_advanced {
            comparable_agent
                .conversation
                .operation
                .clone_from(&conversation.operation);
            if updated.managed_guidance_revision >= conversation.managed_guidance_revision {
                comparable_agent.conversation.managed_guidance_revision =
                    conversation.managed_guidance_revision;
            }
        }
        if first_message_advanced {
            comparable_agent
                .conversation
                .first_message
                .clone_from(&conversation.first_message);
        }
        // Queued input stays on this turn while its approval state advances.
        if (control == Some(AgentOperationKind::Interrupt)
            || (control.is_none()
                && conversation.active_turn.is_some()
                && updated.last_seq > conversation.last_seq))
            && matches!(
                agent.status,
                AgentStatus::Working | AgentStatus::WaitingApproval
            )
            && matches!(
                updated_agent.status,
                AgentStatus::Working | AgentStatus::WaitingApproval
            )
        {
            comparable_agent.status = agent.status;
        }
    } else if control.is_none()
        && matches!(
            updated_agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        )
        && updated.last_seq > conversation.last_seq
        && updated
            .active_turn
            .is_none_or(|turn| turn <= updated.last_seq)
        && updated.managed_guidance_revision >= conversation.managed_guidance_revision
        && operation_progress(conversation, updated, true)
        && first_message_progress(conversation, updated, true)
        && (updated.active_turn.is_none()
            || updated.operation.is_some()
            || updated.first_message.is_some())
    {
        comparable_agent.status = agent.status;
        comparable_agent.conversation.active_turn = conversation.active_turn;
        comparable_agent
            .conversation
            .turn_timeout
            .clone_from(&conversation.turn_timeout);
        comparable_agent.conversation.last_seq = conversation.last_seq;
        comparable_agent
            .conversation
            .operation
            .clone_from(&conversation.operation);
        comparable_agent
            .conversation
            .first_message
            .clone_from(&conversation.first_message);
        comparable_agent.conversation.managed_guidance_revision =
            conversation.managed_guidance_revision;
        if monotonic_usage_totals(conversation, updated) {
            comparable_agent
                .conversation
                .observations
                .usage
                .clone_from(&conversation.observations.usage);
        }
    }
    comparable_agent
}
