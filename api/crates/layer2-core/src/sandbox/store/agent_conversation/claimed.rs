use cma_operation_runner::turn_publication::{
    claimed_admission, claimed_input, claimed_parent, claimed_timeout_allows, ClaimedAdmission,
    ClaimedAdmissionStep, ClaimedParent, ClaimedParentStep, InputChange, PublicationScope,
    SkillLog,
};

use super::{
    queued_dispatch_recovery, Agent, AgentConversationMutation, AgentLogKind, Sandbox,
    SandboxStoreError,
};

/// Borrow the sequences and event kinds from both original conversation records.
fn input_change(current: &Agent, mutation: &AgentConversationMutation) -> bool {
    let old = &current.conversation;
    let next = &mutation.agent.conversation;
    let logs: Vec<_> = mutation
        .agent_logs
        .iter()
        .map(crate::sandbox::turn_timeout::publication_log)
        .collect();
    let old_queue: Vec<_> = old
        .queued_messages
        .iter()
        .map(|message| message.sequence)
        .collect();
    let new_queue: Vec<_> = next
        .queued_messages
        .iter()
        .map(|message| message.sequence)
        .collect();
    claimed_input(InputChange {
        logs: &logs,
        old_operation: old.operation.as_ref().map(|operation| operation.sequence),
        new_operation: next.operation.as_ref().map(|operation| operation.sequence),
        old_queue: &old_queue,
        new_queue: &new_queue,
        old_first_message: old
            .first_message
            .as_ref()
            .map(|message| (message.attempt, message.recovery_generation)),
        new_first_message: next
            .first_message
            .as_ref()
            .map(|message| (message.attempt, message.recovery_generation)),
    })
}

// formal: open — Apply the claimed publication rules to the current Agent, proposed mutation and parent. Exact skill and queued recovery construction and parent validation remain separate calls. | cma_operation_runner::turn_publication::{claimed_input, claimed_timeout_allows, claimed_admission, claimed_parent}
pub(super) fn validate(
    current: &Agent,
    parent: Option<&Sandbox>,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let blocks = current
        .conversation
        .turn_timeout
        .as_ref()
        .is_some_and(|timeout| timeout.blocks_dispatch());
    if blocks
        && !claimed_timeout_allows(
            blocks,
            input_change(current, mutation),
            current.conversation.turn_timeout == mutation.agent.conversation.turn_timeout,
        )
    {
        return Err(SandboxStoreError::Conflict);
    }
    crate::sandbox::agent_preferences::validate_preferences_mutation(current, mutation)?;
    crate::sandbox::agent_managed_context::validate_mutation(current, mutation)?;
    crate::sandbox::agent_settings_validation::validate_settings_mutation(current, mutation)?;
    let skill_admission =
        crate::sandbox::agent_live_skills::is_install_admission(current, &mutation.agent);
    let skill = mutation
        .agent
        .work
        .live_skills
        .last()
        .map(|skill| skill.reference.id.as_str());
    let skill_log = match mutation.agent_logs.as_slice() {
        [AgentLogKind::SkillInstallationChanged { skill_id, status }] => Some(SkillLog {
            id: skill_id.as_str(),
            pending: *status == crate::sandbox::AgentSkillInstallStatus::Pending,
        }),
        _ => None,
    };
    let stage = claimed_admission(ClaimedAdmission {
        work_changed: current.work != mutation.agent.work,
        skill_admission,
        skill,
        skill_log,
        parent_status: parent.map(|parent| parent.status),
        title_changed: current.conversation.preferences.title
            != mutation.agent.conversation.preferences.title,
        input: input_change(current, mutation),
        guard: mutation.admission_guard.is_some(),
        settings: mutation.settings_fence.is_some(),
        execution: mutation.execution_fence.is_some(),
        trigger: mutation.trigger_execution_fence.is_some(),
    });
    let admission = match stage {
        ClaimedAdmissionStep::Conflict => return Err(SandboxStoreError::Conflict),
        ClaimedAdmissionStep::Unguarded => return Ok(()),
        ClaimedAdmissionStep::CheckParent(admission) => admission,
    };
    let observed = parent.map(|parent| ClaimedParent {
        scope: PublicationScope {
            sandbox: parent.id.as_str(),
            owner: parent.owner.as_str(),
        },
        status: parent.status,
        checkpoint_capture: parent.lifecycle.checkpoint_capture.is_some(),
        queue_recovery: queued_dispatch_recovery(current, parent, mutation),
    });
    match claimed_parent(
        observed,
        PublicationScope {
            sandbox: current.sandbox_id.as_str(),
            owner: current.owner.as_str(),
        },
        PublicationScope {
            sandbox: mutation.agent.sandbox_id.as_str(),
            owner: mutation.agent.owner.as_str(),
        },
        admission,
    ) {
        ClaimedParentStep::Conflict => return Err(SandboxStoreError::Conflict),
        ClaimedParentStep::CheckpointInProgress => {
            return Err(SandboxStoreError::CheckpointInProgress)
        }
        ClaimedParentStep::CheckGuard => {}
    }
    let parent = parent.ok_or(SandboxStoreError::Conflict)?;
    if mutation.admission_guard.as_ref() != Some(&super::SandboxMutationGuard::capture(parent)) {
        return Err(SandboxStoreError::Conflict);
    }
    parent
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}
