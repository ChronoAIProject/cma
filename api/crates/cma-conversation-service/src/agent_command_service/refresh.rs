use super::{
    admission_rules::Refresh,
    queue_rules::opens_response,
    record::{agent_state, booted, order, parent_state},
    refresh_rules::{
        follows_turn, gained_binding, pinned_observation, regressed, retained_refresh, Retained,
    },
    *,
};
use layer2_core::{
    sandbox::{Agent, AgentOperationKind, Sandbox, SandboxStatus},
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
    // formal: core — Say how a command may follow a newer observation of its Agent. | Records of Sandbox Domain | A message of an Agent in its creation has its own form. The lineage of the creation is checked by the Agent record. Also decided by agent_command_service::refresh_rules::pinned_observation, agent_command_service::queue_rules::opens_response. | agent_command_service::refresh_rules::retained_refresh
    pub(super) fn capture(
        authorization: &AuthorizedResource,
        submission: &CommandSubmission,
        request: &CommandReservation,
        binding_policy: Option<Option<u64>>,
    ) -> Self {
        if pinned_observation(
            submission.expected_agent_revision,
            binding_revision(request.binding.as_ref()),
        ) {
            return Self::Disabled;
        }
        let lineage = &authorization.snapshot.lineage;
        let Some(agent) = lineage.agent.as_ref() else {
            return Self::Disabled;
        };
        let command = &request.envelope.command;
        if opens_response(work(command)) {
            if let Some(workspace) = lineage.workspace.as_ref() {
                let creation = agent
                    .bootstrap_lineage(&lineage.sandbox, workspace)
                    .or_else(|| agent.prepared_creation_lineage(&lineage.sandbox, workspace));
                if creation.is_some() {
                    return Self::Creation;
                }
            }
        }
        match retained_refresh(
            Retained {
                pinned: binding_policy,
                stop_requested: agent.requested_stop_reason.is_some(),
                conversation: agent.conversation.conversation_id.as_deref(),
                runtime_generation: agent.conversation.runtime_generation,
                booted: booted(lineage.sandbox.runtime.as_ref()),
                parent: parent_state(lineage.sandbox.status),
                state: agent_state(agent.status),
                active_turn: agent.conversation.active_turn,
                may_interrupt: agent.capabilities.supports(RuntimeCapability::Interrupt),
                may_steer: agent.capabilities.supports(RuntimeCapability::Steer),
            },
            work(command),
            order(command),
            command.external_event().is_some(),
        ) {
            Refresh::Disabled => Self::Disabled,
            Refresh::Creation => Self::Creation,
            Refresh::Retained => Self::Retained,
            Refresh::RetainedControl => Self::RetainedControl(command.kind()),
        }
    }

    // formal: no decision — Name each form one by one.
    pub(super) fn named(self) -> Refresh {
        match self {
            Self::Disabled => Refresh::Disabled,
            Self::Creation => Refresh::Creation,
            Self::Retained => Refresh::Retained,
            Self::RetainedControl(_) => Refresh::RetainedControl,
        }
    }

    // formal: core — Return the observed Agent for an ordinary message that follows its turn. | Command record of Layer 2 | The request itself says whether it is an ordinary message. | agent_command_service::refresh_rules::follows_turn
    pub(super) fn retained_append<'a>(
        self,
        authorized: &'a AuthorizedResource,
        request: &CommandReservation,
    ) -> Option<&'a Agent> {
        let observed = authorized.snapshot.lineage.agent.as_ref()?;
        if !follows_turn(self.named(), observed.conversation.active_turn) {
            return None;
        }
        request.is_ordinary_append().then_some(observed)
    }

    // formal: no decision — Name each form for the log.
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Disabled => "revision_refresh_disabled",
            Self::Creation => "creation_revision_conflict",
            Self::Retained => "retained_revision_conflict",
            Self::RetainedControl(_) => "retained_control_revision_conflict",
        }
    }

    // formal: core — Name what has changed in the target. | Records of Sandbox Domain | A new binding is named before any other value is compared. | agent_command_service::refresh_rules::gained_binding
    pub(super) fn target_mismatches(
        self,
        previous: &AuthorizedResource,
        next: &AuthorizedResource,
        fresh: &CommandReservation,
    ) -> Vec<&'static str> {
        if gained_binding(self.named(), binding_revision(fresh.binding.as_ref())) {
            return vec!["binding"];
        }
        match self {
            Self::Disabled => vec!["refresh_disabled"],
            Self::Creation => creation_target_mismatches(previous, next),
            Self::Retained => retained_target_mismatches(previous, next, None),
            Self::RetainedControl(kind) => retained_target_mismatches(previous, next, Some(kind)),
        }
    }
}

// formal: blocked — Name every changed value of an Agent in its creation. | Records of Sandbox Domain | The identity of the four records is compared field by field, and an older revision is a change. | command_record_names::every_changed_value_of_a_creation_is_named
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
    if regressed(agent.revision, updated.revision) {
        fields.push("agent.revision_regressed");
    }
    if regressed(previous.sandbox.revision, next.sandbox.revision) {
        fields.push("sandbox.revision_regressed");
    }
    fields
}

// formal: blocked — Name every changed value of a running Agent. | Records of Sandbox Domain | Only the progress of its turn may differ. A change that has no name of its own is still named. | command_record_names::every_changed_value_of_a_running_agent_is_named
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
    if regressed(agent.revision, updated_agent.revision) {
        fields.push("agent.revision_regressed");
    }
    if regressed(previous.sandbox.revision, next.sandbox.revision) {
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

// formal: blocked — Name the changed fields of two Agent records. | Agent record of Sandbox Domain | Each field is compared by its own equality. | command_record_names::every_changed_value_of_a_running_agent_is_named
fn record_agent_fields(fields: &mut Vec<&'static str>, previous: &Agent, next: &Agent) {
    changed_fields!(fields, previous, next, "agent.";
        id, worktree_id, workspace_id, sandbox_id, owner, creation_key, creation_fingerprint,
        profile, capabilities, status, failure, title, created_at, ready_at, stopped_at,
        requested_stop_reason, stop_reason, deleted_at, origin);
    let (previous_work, next_work) = (&previous.work, &next.work);
    let before = fields.len();
    changed_fields!(fields, previous_work, next_work, "agent.work.";
        worktree_recoveries, live_skills, warm_conversation_id);
    if previous.operation_lease() != next.operation_lease() {
        fields.push("agent.work.op_lease");
    }
    if previous.operation_fence() != next.operation_fence() {
        fields.push("agent.work.operation_fence");
    }
    changed_fields!(fields, previous_work, next_work, "agent.work.";
        ready_at, next_fence, pre_restart_command_order, attempts, lease, receipts, cleanup_debt, cleanup_not_before,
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

// formal: blocked — Name the changed fields of two Sandbox records. | Sandbox record of Sandbox Domain | Each field is compared by its own equality. | command_record_names::every_changed_value_of_a_running_agent_is_named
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
        let previous =
            layer2_core::sandbox::command_test_support::retained_agent("agt_a", "conversation", 3);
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
