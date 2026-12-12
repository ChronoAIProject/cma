use super::*;
use crate::sandbox::{
    Agent, AgentOperationDelivery, AgentOperationIntent, AgentOperationKind, AgentOperationRecord,
    AgentStatus, ConversationState, FirstMessageDelivery, FirstMessageRecord, Sandbox,
    SandboxStatus,
};
use crate::RuntimeCapability;

macro_rules! changed_fields {
    ($fields:expr, $previous:expr, $next:expr, $prefix:literal; $($field:ident),+ $(,)?) => {
        $(if $previous.$field != $next.$field {
            $fields.push(concat!($prefix, stringify!($field)));
        })+
    };
}

#[derive(Clone, Copy)]
pub(super) enum RevisionRefresh {
    Disabled,
    Creation,
    Retained,
    RetainedControl(AgentOperationKind),
}

impl RevisionRefresh {
    pub(super) fn capture(
        authorization: &AuthorizedResource,
        submission: &CommandSubmission,
        request: &CommandReservation,
        ordinary_admission: bool,
    ) -> Self {
        if submission.expected_agent_revision.is_some() || request.binding.is_some() {
            return Self::Disabled;
        }
        let lineage = &authorization.snapshot.lineage;
        let Some(agent) = lineage.agent.as_ref() else {
            return Self::Disabled;
        };
        if matches!(request.envelope.command, AgentCommand::Message { .. })
            && lineage.workspace.as_ref().is_some_and(|workspace| {
                agent
                    .bootstrap_lineage(&lineage.sandbox, workspace)
                    .or_else(|| agent.prepared_creation_lineage(&lineage.sandbox, workspace))
                    .is_some()
            })
        {
            return Self::Creation;
        }
        let retained_ready = ordinary_admission
            && agent.requested_stop_reason.is_none()
            && agent.conversation.conversation_id.is_some()
            && agent.conversation.runtime_generation.is_some()
            && lineage.sandbox.status == SandboxStatus::Active
            && lineage.sandbox.runtime.as_ref().is_some_and(|runtime| {
                runtime
                    .boot_id
                    .as_ref()
                    .is_some_and(|boot| !boot.trim().is_empty())
            });
        if !retained_ready {
            return Self::Disabled;
        }
        match &request.envelope.command {
            AgentCommand::Message {
                input,
                order: AgentInputOrder::Append | AgentInputOrder::AfterLatestTurn { .. },
                ..
            } if input.external_event().is_none()
                && matches!(
                    agent.status,
                    AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
                ) =>
            {
                Self::Retained
            }
            AgentCommand::Interrupt
                if agent.conversation.active_turn.is_some()
                    && matches!(
                        agent.status,
                        AgentStatus::Working | AgentStatus::WaitingApproval
                    )
                    && agent.capabilities.supports(RuntimeCapability::Interrupt) =>
            {
                Self::RetainedControl(AgentOperationKind::Interrupt)
            }
            AgentCommand::Steer { .. }
                if agent.conversation.active_turn.is_some()
                    && agent.status == AgentStatus::Working
                    && agent.capabilities.supports(RuntimeCapability::Steer) =>
            {
                Self::RetainedControl(AgentOperationKind::Steer)
            }
            AgentCommand::AnswerApproval { .. }
                if agent.conversation.active_turn.is_some()
                    && agent.status == AgentStatus::WaitingApproval =>
            {
                Self::RetainedControl(AgentOperationKind::AnswerApproval)
            }
            _ => Self::Disabled,
        }
    }

    pub(super) fn enabled(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    pub(super) fn retained_append<'a>(
        self,
        authorized: &'a AuthorizedResource,
        request: &CommandReservation,
    ) -> Option<&'a Agent> {
        let observed = authorized.snapshot.lineage.agent.as_ref()?;
        (matches!(self, Self::Retained)
            && observed.conversation.active_turn.is_some()
            && request.is_ordinary_append())
        .then_some(observed)
    }

    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Disabled => "revision_refresh_disabled",
            Self::Creation => "creation_revision_conflict",
            Self::Retained => "retained_revision_conflict",
            Self::RetainedControl(_) => "retained_control_revision_conflict",
        }
    }

    pub(super) fn target_mismatches(
        self,
        previous: &AuthorizedResource,
        next: &AuthorizedResource,
        fresh: &CommandReservation,
    ) -> Vec<&'static str> {
        match self {
            Self::Disabled => vec!["refresh_disabled"],
            Self::Creation => creation_target_mismatches(previous, next),
            Self::Retained | Self::RetainedControl(_) if fresh.binding.is_some() => vec!["binding"],
            Self::Retained => retained_target_mismatches(previous, next, None),
            Self::RetainedControl(kind) => retained_target_mismatches(previous, next, Some(kind)),
        }
    }
}

fn creation_target_mismatches(
    previous: &AuthorizedResource,
    next: &AuthorizedResource,
) -> Vec<&'static str> {
    let previous = &previous.snapshot.lineage;
    let next = &next.snapshot.lineage;
    let (Some(agent), Some(updated)) = (&previous.agent, &next.agent) else {
        return vec!["agent_missing"];
    };
    let (Some(workspace), Some(refreshed_workspace)) = (&previous.workspace, &next.workspace)
    else {
        return vec!["workspace_missing"];
    };
    let (Some(worktree), Some(refreshed_worktree)) = (&previous.worktree, &next.worktree) else {
        return vec!["worktree_missing"];
    };
    let mut fields = Vec::new();
    changed_fields!(fields, agent, updated, "agent.";
        id, owner, sandbox_id, workspace_id, worktree_id, creation_key,
        creation_fingerprint, created_at, origin);
    changed_fields!(fields, previous.sandbox, next.sandbox, "sandbox.";
        id, owner, created_at, origin);
    changed_fields!(fields, workspace, refreshed_workspace, "workspace.";
        id, owner, sandbox_id, origin, profile, path, created_at);
    changed_fields!(fields, worktree, refreshed_worktree, "worktree.";
        id, owner, sandbox_id, workspace_id, agent_id, path);
    if updated.revision < agent.revision {
        fields.push("agent.revision_regressed");
    }
    if next.sandbox.revision < previous.sandbox.revision {
        fields.push("sandbox.revision_regressed");
    }
    fields
}

fn retained_target_mismatches(
    previous: &AuthorizedResource,
    next: &AuthorizedResource,
    control: Option<AgentOperationKind>,
) -> Vec<&'static str> {
    let previous = &previous.snapshot.lineage;
    let next = &next.snapshot.lineage;
    let (Some(agent), Some(updated_agent)) = (&previous.agent, &next.agent) else {
        return vec!["agent_missing"];
    };
    let mut fields = Vec::new();
    if updated_agent.revision < agent.revision {
        fields.push("agent.revision_regressed");
    }
    if next.sandbox.revision < previous.sandbox.revision {
        fields.push("sandbox.revision_regressed");
    }
    changed_fields!(fields, previous, next, ""; workspace, worktree);
    if !fields.is_empty() {
        return fields;
    }
    let comparable_agent = normalize_retained_progress(agent, updated_agent, control);
    let mut comparable_sandbox = next.sandbox.clone();
    comparable_sandbox.revision = previous.sandbox.revision;
    comparable_sandbox
        .updated_at
        .clone_from(&previous.sandbox.updated_at);
    if next.sandbox.status == SandboxStatus::Active {
        comparable_sandbox
            .last_activity_at
            .clone_from(&previous.sandbox.last_activity_at);
    }
    if &comparable_agent != agent {
        record_agent_fields(&mut fields, agent, &comparable_agent);
        if fields.is_empty() {
            fields.push("agent.other");
        }
    }
    if comparable_sandbox != previous.sandbox {
        let before = fields.len();
        record_sandbox_fields(&mut fields, &previous.sandbox, &comparable_sandbox);
        if fields.len() == before {
            fields.push("sandbox.other");
        }
    }
    fields
}

impl CommandReservation {
    fn is_ordinary_append(&self) -> bool {
        self.binding.is_none()
            && self.envelope.continuation.is_none()
            && matches!(
                &self.envelope.command,
                AgentCommand::Message { order: AgentInputOrder::Append, input, .. }
                    if input.external_event().is_none()
            )
    }

    /// Only an unpinned append can follow output on the same live turn.
    /// All other observations, including the parent guard, remain exact.
    pub fn validate_retained_append(
        &self,
        observed: &Agent,
        current: &Agent,
        parent: &Sandbox,
    ) -> Result<(), CommandLedgerError> {
        if self.expected_agent_revision == observed.revision
            && observed.revision < current.revision
            && self.is_ordinary_append()
            && parent.status == SandboxStatus::Active
            && observed.conversation.conversation_id.is_some()
            && observed.conversation.runtime_generation.is_some()
            && observed.conversation.active_turn.is_some()
            && observed.conversation.active_turn == current.conversation.active_turn
            && current.conversation.last_seq > observed.conversation.last_seq
            && normalize_retained_progress(observed, current, None) == *observed
        {
            let mut advanced = self.clone();
            advanced.expected_agent_revision = current.revision;
            return validate_command_reservation(&advanced, current, parent);
        }
        validate_command_reservation(self, current, parent)
    }
}

fn normalize_retained_progress(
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

fn record_agent_fields(fields: &mut Vec<&'static str>, previous: &Agent, next: &Agent) {
    changed_fields!(fields, previous, next, "agent.";
        id, worktree_id, workspace_id, sandbox_id, owner, creation_key, creation_fingerprint,
        profile, capabilities, status, failure, title, created_at, ready_at, stopped_at,
        requested_stop_reason, stop_reason, deleted_at, origin);
    let (previous_work, next_work) = (&previous.work, &next.work);
    let before = fields.len();
    changed_fields!(fields, previous_work, next_work, "agent.work.";
        worktree_recoveries, live_skills, warm_conversation_id, op_lease, operation_fence,
        ready_at, next_fence,
        pre_restart_command_order, attempts, lease, receipts, cleanup_debt, cleanup_not_before,
        resolved_skills);
    if fields.len() == before && previous_work != next_work {
        fields.push("agent.work.other");
    }
    let (previous_conversation, next_conversation) = (&previous.conversation, &next.conversation);
    let before = fields.len();
    changed_fields!(fields, previous_conversation, next_conversation, "agent.conversation.";
        settings, preferences, managed_guidance_revision, conversation_id, runtime_generation,
        last_seq, first_message, active_turn, turn_timeout, operation, queued_messages);
    let (previous_observations, next_observations) = (
        &previous_conversation.observations,
        &next_conversation.observations,
    );
    changed_fields!(fields, previous_observations, next_observations, "agent.conversation.observations.";
        metadata, usage, task_acceptance);
    if fields.len() == before && previous_conversation != next_conversation {
        fields.push("agent.conversation.other");
    }
}

fn record_sandbox_fields(fields: &mut Vec<&'static str>, previous: &Sandbox, next: &Sandbox) {
    changed_fields!(fields, previous, next, "sandbox.";
        id, owner, name, origin, profile, status, failure, runtime, credential, work, limits,
        lifecycle, last_activity_at, created_at, retired_at, purge_after);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_target_diagnostics_name_changed_fields_without_values() {
        let previous = crate::sandbox::tests::agent();
        let mut next = previous.clone();
        next.title = Some("example title".into());
        next.conversation.last_seq += 1;
        next.conversation.observations.metadata.description = Some("example description".into());
        let mut fields = Vec::new();
        record_agent_fields(&mut fields, &previous, &next);
        assert_eq!(
            fields,
            [
                "agent.title",
                "agent.conversation.last_seq",
                "agent.conversation.observations.metadata"
            ]
        );
    }
}
