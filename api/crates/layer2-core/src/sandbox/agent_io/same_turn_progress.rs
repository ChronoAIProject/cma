//! Whether a later Agent record only continues the observed one.

use crate::sandbox::{
    Agent, AgentOperationDelivery, AgentOperationIntent, AgentOperationKind, AgentOperationRecord,
    AgentStatus, ConversationState, FirstMessageDelivery, FirstMessageRecord,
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

#[doc(hidden)]
pub fn normalize_retained_progress(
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

fn monotonic_usage_totals(previous: &ConversationState, updated: &ConversationState) -> bool {
    let previous_usage = previous.observations.usage.as_ref();
    updated.observations.usage.as_ref().is_some_and(|usage| {
        Some(&usage.conversation_id) == updated.conversation_id.as_ref()
            && previous_usage.is_none_or(|prev| {
                prev.input_tokens <= usage.input_tokens && prev.output_tokens <= usage.output_tokens
            })
    })
}

fn monotonic_usage(previous: &ConversationState, updated: &ConversationState) -> bool {
    let previous_usage = previous.observations.usage.as_ref();
    monotonic_usage_totals(previous, updated)
        && updated
            .observations
            .usage
            .as_ref()
            .is_some_and(|usage| match previous.active_turn {
                Some(seq) => usage
                    .current_turn
                    .as_ref()
                    .is_some_and(|t| t.turn_sequence == seq),
                None => {
                    previous_usage != Some(usage)
                        && previous_usage.and_then(|p| p.current_turn.as_ref())
                            == usage.current_turn.as_ref()
                }
            })
}

fn operation_progress(
    previous: &ConversationState,
    next: &ConversationState,
    allow_turn: bool,
) -> bool {
    if previous.operation == next.operation {
        return true;
    }
    let Some(observed) = next.operation.as_ref() else {
        return false;
    };
    if matches!(observed.intent, AgentOperationIntent::UpdateSettings { .. })
        || previous.runtime_generation != Some(observed.runtime_generation)
    {
        return false;
    }
    match previous.operation.as_ref() {
        Some(prev) if prev.sequence == observed.sequence => {
            advances_operation_delivery(prev, observed)
        }
        Some(prev) if observed.sequence > prev.sequence => {
            allow_turn
                || previous.active_turn == Some(observed.turn_sequence)
                || matches!(observed.intent, AgentOperationIntent::RefreshContext { .. })
        }
        None => {
            allow_turn
                || previous.active_turn == Some(observed.turn_sequence)
                || matches!(observed.intent, AgentOperationIntent::RefreshContext { .. })
        }
        Some(_) => false,
    }
}

fn advances_operation_delivery(
    previous: &AgentOperationRecord,
    next: &AgentOperationRecord,
) -> bool {
    if previous.sequence != next.sequence
        || previous.runtime_generation != next.runtime_generation
        || previous.turn_sequence != next.turn_sequence
        || previous.intent != next.intent
        || previous.dispatch_fenced_at != next.dispatch_fenced_at
    {
        return false;
    }
    let mut expected = previous.clone();
    match (previous.state, next.state) {
        (AgentOperationDelivery::DispatchFenced, AgentOperationDelivery::WriteConfirmed) => {
            next.write_confirmed_at
                .as_ref()
                .is_some_and(|at| expected.mark_write_confirmed(at.clone()).is_ok())
                && &expected == next
        }
        (AgentOperationDelivery::DispatchFenced, AgentOperationDelivery::ExecutionObserved) => {
            next.write_confirmed_at
                .as_ref()
                .is_none_or(|at| expected.mark_write_confirmed(at.clone()).is_ok())
                && next
                    .execution_observed_at
                    .as_ref()
                    .is_some_and(|at| expected.mark_execution_observed(at.clone()).is_ok())
                && &expected == next
        }
        (AgentOperationDelivery::WriteConfirmed, AgentOperationDelivery::ExecutionObserved) => {
            next.execution_observed_at
                .as_ref()
                .is_some_and(|at| expected.mark_execution_observed(at.clone()).is_ok())
                && &expected == next
        }
        _ => false,
    }
}

fn first_message_progress(
    previous: &ConversationState,
    next: &ConversationState,
    allow_turn_boundary: bool,
) -> bool {
    if previous.first_message == next.first_message {
        return true;
    }
    let (Some(prev), Some(updated)) = (&previous.first_message, &next.first_message) else {
        return false;
    };
    advances_first_message(prev, updated, allow_turn_boundary)
}

fn first_message_rank(state: FirstMessageDelivery) -> Option<u8> {
    match state {
        FirstMessageDelivery::Queued => Some(0),
        FirstMessageDelivery::DispatchFenced => Some(1),
        FirstMessageDelivery::WriteConfirmed => Some(2),
        FirstMessageDelivery::ExecutionObserved => Some(3),
        FirstMessageDelivery::Completed => Some(4),
        FirstMessageDelivery::Failed | FirstMessageDelivery::RecoveryRequired => None,
    }
}

fn advances_first_message(
    previous: &FirstMessageRecord,
    next: &FirstMessageRecord,
    allow_turn_boundary: bool,
) -> bool {
    if previous.desktop != next.desktop
        || previous.common_binding != next.common_binding
        || previous.origin_key != next.origin_key
        || previous.text != next.text
        || previous.payload_sha256 != next.payload_sha256
        || previous.purpose != next.purpose
        || previous.queued_at != next.queued_at
        || previous.recovery_generation != next.recovery_generation
    {
        return false;
    }
    let (Some(prev_rank), Some(next_rank)) = (
        first_message_rank(previous.state),
        first_message_rank(next.state),
    ) else {
        return false;
    };
    if next_rank <= prev_rank {
        return false;
    }
    allow_turn_boundary
        || (prev_rank >= 1
            && next_rank <= 3
            && previous.turn_sequence == next.turn_sequence
            && previous.fence_sequence == next.fence_sequence
            && previous.attempt == next.attempt
            && previous.dispatch_generation == next.dispatch_generation
            && previous.dispatch_fenced_at == next.dispatch_fenced_at)
}
