//! Validate retained managed context and derive its exact settings projection.

use super::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};
use super::{Agent, AgentOperationIntent, AgentOperationRecord};

impl Agent {
    pub fn managed_context_for_replay(&self) -> Option<&AgentOperationRecord> {
        self.conversation.operation.as_ref().filter(|op| {
            matches!(
                retained_recovery(op.intent.kind(), op.state, ReplayEvidence::Pending),
                RecoveryAction::ReplayContext
            )
        })
    }
}

pub(super) fn validate_mutation(
    current: &Agent,
    mutation: &super::store::AgentConversationMutation,
) -> Result<(), super::store::SandboxStoreError> {
    use super::store::SandboxStoreError as Error;
    let next = &mutation.agent;
    let admission = next.conversation.operation.as_ref().filter(|op| {
        current
            .conversation
            .operation
            .as_ref()
            .is_none_or(|old| old.sequence != op.sequence)
    });
    if let Some(operation) = admission {
        if let AgentOperationIntent::RefreshContext {
            revision,
            settings,
            working_directory,
            ..
        } = &operation.intent
        {
            if !super::agent_live_skills::idle(current)
                || *revision <= current.conversation.managed_guidance_revision
                || settings != &current.settings()
                || working_directory
                    != &current.conversation.observations.metadata.working_directory
                || mutation.admission_guard.is_none()
                || current.conversation.settings != next.conversation.settings
                || operation.state != super::AgentOperationDelivery::DispatchFenced
            {
                return Err(Error::Conflict);
            }
        }
    }
    if current.conversation.managed_guidance_revision == next.conversation.managed_guidance_revision
    {
        return Ok(());
    }
    let old = current
        .conversation
        .operation
        .as_ref()
        .ok_or(Error::Conflict)?;
    let new = next
        .conversation
        .operation
        .as_ref()
        .ok_or(Error::Conflict)?;
    let AgentOperationIntent::RefreshContext { revision, .. } = &old.intent else {
        return Err(Error::Conflict);
    };
    if !old.blocks_dispatch()
        || old.sequence != new.sequence
        || old.intent != new.intent
        || new.state != super::AgentOperationDelivery::ExecutionObserved
        || *revision != next.conversation.managed_guidance_revision
        || *revision <= current.conversation.managed_guidance_revision
        || mutation.admission_guard.is_some()
        || !valid_settings_confirmation(current, mutation)
    {
        return Err(Error::Conflict);
    }
    Ok(())
}

/// Derive only the managed prefix from the exact retained operation. Owner text,
/// model, effort and permission remain unchanged; replay never uses new policy.
pub fn confirmed_settings(
    agent: &Agent,
    intent: &AgentOperationIntent,
) -> Result<Option<super::AgentSettings>, super::SandboxModelError> {
    let mut configured = agent.conversation.settings.clone();
    let AgentOperationIntent::RefreshContext {
        guidance,
        previous_guidance,
        ..
    } = intent
    else {
        return Err(super::SandboxModelError::invalid_value(
            "agent.managed_context.intent",
        ));
    };
    if let Some(settings) = configured.as_mut() {
        if let Some(original) = settings.system_prompt.as_ref() {
            let owner = previous_guidance
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(guidance.as_str()))
                .filter_map(|prefix| {
                    if original == prefix {
                        Some((prefix.len(), ""))
                    } else {
                        original
                            .strip_prefix(prefix)
                            .and_then(|suffix| suffix.strip_prefix("\n\n"))
                            .map(|owner| (prefix.len(), owner))
                    }
                })
                .max_by_key(|(length, _)| *length)
                .map_or(original.as_str(), |(_, owner)| owner);
            settings.system_prompt = Some(if owner.is_empty() {
                guidance.clone()
            } else {
                format!("{guidance}\n\n{owner}")
            });
            settings.validate()?;
        }
    }
    Ok(configured)
}

pub(super) fn valid_settings_confirmation(
    current: &Agent,
    mutation: &super::store::AgentConversationMutation,
) -> bool {
    let Some(old) = current.conversation.operation.as_ref() else {
        return false;
    };
    let Some(new) = mutation.agent.conversation.operation.as_ref() else {
        return false;
    };
    let AgentOperationIntent::RefreshContext { revision, .. } = &old.intent else {
        return false;
    };
    old.blocks_dispatch()
        && old.sequence == new.sequence
        && old.intent == new.intent
        && new.state == super::AgentOperationDelivery::ExecutionObserved
        && mutation.admission_guard.is_none()
        && mutation.agent.conversation.managed_guidance_revision == *revision
        && confirmed_settings(current, &old.intent).ok().as_ref()
            == Some(&mutation.agent.conversation.settings)
}
