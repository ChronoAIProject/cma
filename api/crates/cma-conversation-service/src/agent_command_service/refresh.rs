use super::*;
use layer2_core::{
    sandbox::{Agent, AgentOperationKind, AgentStatus, Sandbox, SandboxStatus},
    RuntimeCapability,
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
        let previous = layer2_core::sandbox::command_test_support::retained_agent(
            "agt_a",
            "conversation",
            3,
        );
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
