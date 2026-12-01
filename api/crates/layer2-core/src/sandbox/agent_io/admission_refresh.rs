use super::*;
use crate::sandbox::{
    Agent, AgentOperationDelivery, AgentOperationIntent, AgentStatus, AgentWorkStep,
    ConversationState, Sandbox, SandboxStatus,
};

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
}

impl RevisionRefresh {
    pub(super) fn capture(
        authorization: &AuthorizedResource,
        submission: &CommandSubmission,
        request: &CommandReservation,
        ordinary_admission: bool,
    ) -> Self {
        if submission.expected_agent_revision.is_some()
            || request.binding.is_some()
            || !matches!(request.envelope.command, AgentCommand::Message { .. })
        {
            return Self::Disabled;
        }
        let lineage = &authorization.snapshot.lineage;
        let Some(agent) = lineage.agent.as_ref() else {
            return Self::Disabled;
        };
        if lineage.workspace.as_ref().is_some_and(|workspace| {
            agent
                .bootstrap_lineage(&lineage.sandbox, workspace)
                .or_else(|| agent.prepared_creation_lineage(&lineage.sandbox, workspace))
                .is_some()
        }) {
            return Self::Creation;
        }
        if ordinary_admission
            && matches!(&request.envelope.command, AgentCommand::Message {
                input, order: AgentInputOrder::Append, ..
            } if input.external_event().is_none())
            && matches!(agent.status, AgentStatus::Ready | AgentStatus::Working)
            && agent.requested_stop_reason.is_none()
            && agent.conversation.conversation_id.is_some()
            && agent.conversation.runtime_generation.is_some()
            && lineage.sandbox.status == SandboxStatus::Active
            && lineage.sandbox.runtime.as_ref().is_some_and(|runtime| {
                runtime
                    .boot_id
                    .as_ref()
                    .is_some_and(|boot| !boot.trim().is_empty())
            })
        {
            return Self::Retained;
        }
        Self::Disabled
    }

    pub(super) fn enabled(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Disabled => "revision_refresh_disabled",
            Self::Creation => "creation_revision_conflict",
            Self::Retained => "retained_revision_conflict",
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
            Self::Retained if fresh.binding.is_some() => vec!["binding"],
            Self::Retained => retained_target_mismatches(previous, next),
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

/// Only the exact first, bound setup dispatch can move an idle append target
/// to an active turn. Reconstruct the single publication from the previous
/// snapshot, then prove its command dispatch through the permanent ledger.
pub(super) fn onboarding_setup_transition<'a>(
    previous: &AuthorizedResource,
    next: &'a AuthorizedResource,
) -> Option<(
    &'a Agent,
    &'a TriggerFirstMessageBinding,
    &'a crate::sandbox::AgentOperationRecord,
)> {
    use crate::sandbox::{AgentOperationRecord, FirstMessageDelivery};
    let previous = &previous.snapshot.lineage;
    let next = &next.snapshot.lineage;
    if previous.sandbox != next.sandbox
        || previous.workspace != next.workspace
        || previous.worktree != next.worktree
    {
        return None;
    }
    let (agent, updated) = (previous.agent.as_ref()?, next.agent.as_ref()?);
    let first = agent.conversation.first_message.as_ref()?;
    let binding = updated
        .conversation
        .first_message
        .as_ref()?
        .common_binding
        .as_ref()?;
    let operation = updated.conversation.operation.as_ref()?;
    if agent.status != AgentStatus::Ready
        || updated.status != AgentStatus::Working
        || agent.work.step != AgentWorkStep::None
        || agent.conversation.active_turn.is_some()
        || agent.conversation.operation.is_some()
        || first.state != FirstMessageDelivery::Queued
        || first.common_binding.as_ref() != Some(binding)
        || !binding.is_onboarding_setup()
        || binding.require_agent(agent).is_err()
        || binding.require_agent(updated).is_err()
    {
        return None;
    }
    let mut projected = agent.clone();
    let sequence = agent.conversation.last_seq.checked_add(1)?;
    let turn = sequence.checked_add(1)?;
    let generation = agent.conversation.runtime_generation?;
    let at = operation.dispatch_fenced_at.clone();
    let expected_operation = AgentOperationRecord::new(
        sequence,
        generation,
        turn,
        AgentOperationIntent::send_message(&first.text),
        at.clone(),
    )
    .ok()?;
    let dispatch = updated.conversation.first_message.as_ref()?;
    projected
        .conversation
        .first_message
        .as_mut()?
        .fence_dispatch_for(turn, sequence, dispatch.dispatch_generation, at.clone())
        .ok()?;
    projected.conversation.operation = Some(expected_operation);
    projected.conversation.active_turn = Some(turn);
    // Operation, turn start, owner message, status and first-message receipt.
    projected.conversation.last_seq = agent.conversation.last_seq.checked_add(5)?;
    projected.transition(AgentStatus::Working, at, None).ok()?;
    if operation.state == AgentOperationDelivery::WriteConfirmed {
        let confirmed_at = operation.write_confirmed_at.clone()?;
        projected
            .conversation
            .operation
            .as_mut()?
            .mark_write_confirmed(confirmed_at.clone())
            .ok()?;
        projected
            .conversation
            .first_message
            .as_mut()?
            .mark_write_confirmed(confirmed_at.clone())
            .ok()?;
        projected.conversation.last_seq = projected.conversation.last_seq.checked_add(2)?;
        projected.revision = projected.revision.checked_add(1)?;
        projected.updated_at = confirmed_at;
    }
    (&projected == updated).then_some((updated, binding, operation))
}

pub(super) fn onboarding_setup_command_matches(
    binding: &TriggerFirstMessageBinding,
    operation: &crate::sandbox::AgentOperationRecord,
    agent: &Agent,
    command: &AdmittedAgentCommand,
) -> bool {
    let Some(first) = agent.conversation.first_message.as_ref() else {
        return false;
    };
    binding.require_command(command).is_ok()
        && command.status == AgentResponseStatus::InProgress
        && command.work.dispatch.as_ref().is_some_and(|dispatch| {
            dispatch.claim.agent_id == agent.id
                && dispatch.claim.command_id == binding.receipt().envelope.command_id
                && dispatch.claim.fence == first.dispatch_generation
                && dispatch.operation_sequence == operation.sequence
                && dispatch.turn_sequence == operation.turn_sequence
                && dispatch.runtime_generation == operation.runtime_generation
                && dispatch.fenced_at == operation.dispatch_fenced_at
                && matches!(
                    dispatch.delivery,
                    AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::WriteConfirmed
                )
                && command.work.observation.as_ref().is_none_or(|observation| {
                    matches!(
                        observation.delivery,
                        AgentOperationDelivery::DispatchFenced
                            | AgentOperationDelivery::WriteConfirmed
                    ) && observation.event_cursor >= dispatch.operation_sequence
                })
        })
}

fn retained_target_mismatches(
    previous: &AuthorizedResource,
    next: &AuthorizedResource,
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
    let mut comparable_agent = updated_agent.clone();
    comparable_agent.revision = agent.revision;
    comparable_agent.updated_at.clone_from(&agent.updated_at);
    // Ready precedes publication of the already-open connection. A claim or
    // completion of that work changes scheduling, while the comparison below
    // still requires the same conversation, boot, incarnation and custody.
    if agent.status == AgentStatus::Ready
        && updated_agent.status == AgentStatus::Ready
        && agent.work.step == AgentWorkStep::PublishConnection
        && matches!(
            updated_agent.work.step,
            AgentWorkStep::PublishConnection | AgentWorkStep::None
        )
        && updated_agent.work.next_fence >= agent.work.next_fence
        && (updated_agent.work.step.is_pending() || updated_agent.work.lease.is_none())
        && agent.conversation.first_message.is_none()
        && agent.conversation.active_turn.is_none()
    {
        comparable_agent.work.step = agent.work.step;
        comparable_agent.work.next_fence = agent.work.next_fence;
        comparable_agent.work.attempts = agent.work.attempts;
        comparable_agent.work.lease.clone_from(&agent.work.lease);
        comparable_agent
            .work
            .ready_at
            .clone_from(&agent.work.ready_at);
        if updated_agent.work.step == AgentWorkStep::None
            && agent.conversation.last_seq.checked_add(1)
                == Some(updated_agent.conversation.last_seq)
        {
            // Completing PublishConnection appends its single work-step receipt.
            comparable_agent.conversation.last_seq = agent.conversation.last_seq;
        }
    }
    // Output can advance the history cursor while the same turn is active.
    // Keep the turn, retained boot, settings and lifecycle in the comparison.
    let conversation = &agent.conversation;
    let updated = &updated_agent.conversation;
    if conversation.active_turn == updated.active_turn && conversation.last_seq <= updated.last_seq
    {
        // The recorder commits a new usage checkpoint together with a log
        // entry. It does not alter the authority or the target of an append.
        let previous_usage = conversation.observations.usage.as_ref();
        let usage_advanced = conversation.last_seq < updated.last_seq
            && updated.observations.usage.as_ref().is_some_and(|usage| {
                Some(&usage.conversation_id) == updated.conversation_id.as_ref()
                    && previous_usage.is_none_or(|previous| {
                        previous.input_tokens <= usage.input_tokens
                            && previous.output_tokens <= usage.output_tokens
                    })
                    && match conversation.active_turn {
                        Some(sequence) => usage
                            .current_turn
                            .as_ref()
                            .is_some_and(|turn| turn.turn_sequence == sequence),
                        // An idle usage fold appends one usage entry and leaves
                        // the last turn's accounting intact.
                        None => {
                            conversation.last_seq.checked_add(1) == Some(updated.last_seq)
                                && previous_usage != Some(usage)
                                && previous_usage
                                    .and_then(|previous| previous.current_turn.as_ref())
                                    == usage.current_turn.as_ref()
                        }
                    }
            });
        if conversation.active_turn.is_some() || usage_advanced {
            comparable_agent.conversation.last_seq = conversation.last_seq;
        }
        if usage_advanced {
            comparable_agent
                .conversation
                .observations
                .usage
                .clone_from(&conversation.observations.usage);
        }
        // Observation of the already-written message advances delivery on
        // this turn without replacing its operation or changing the target.
        if conversation.last_seq < updated.last_seq
            && observes_confirmed_send(conversation, updated)
        {
            comparable_agent
                .conversation
                .operation
                .clone_from(&conversation.operation);
        }
    }
    let mut comparable_sandbox = next.sandbox.clone();
    comparable_sandbox.revision = previous.sandbox.revision;
    comparable_sandbox
        .updated_at
        .clone_from(&previous.sandbox.updated_at);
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

fn record_agent_fields(fields: &mut Vec<&'static str>, previous: &Agent, next: &Agent) {
    changed_fields!(fields, previous, next, "agent.";
        id, worktree_id, workspace_id, sandbox_id, owner, creation_key, creation_fingerprint,
        profile, capabilities, status, failure, title, created_at, ready_at, stopped_at,
        requested_stop_reason, stop_reason, deleted_at, origin);
    let (previous_work, next_work) = (&previous.work, &next.work);
    let before = fields.len();
    changed_fields!(fields, previous_work, next_work, "agent.work.";
        worktree_recoveries, live_skills, warm_conversation_id, step, ready_at, next_fence,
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

fn observes_confirmed_send(previous: &ConversationState, next: &ConversationState) -> bool {
    let (Some(operation), Some(observed)) = (&previous.operation, &next.operation) else {
        return false;
    };
    if !matches!(operation.intent, AgentOperationIntent::SendMessage { .. })
        || previous.active_turn != Some(operation.turn_sequence)
        || previous.runtime_generation != Some(operation.runtime_generation)
        || operation.state != AgentOperationDelivery::WriteConfirmed
        || observed.state != AgentOperationDelivery::ExecutionObserved
    {
        return false;
    }
    let Some(at) = &observed.execution_observed_at else {
        return false;
    };
    let mut expected = operation.clone();
    expected.mark_execution_observed(at.clone()).is_ok() && &expected == observed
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
