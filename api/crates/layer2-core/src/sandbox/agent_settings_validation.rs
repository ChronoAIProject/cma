use std::sync::Arc;

use super::store::{AgentConversationMutation, AgentStore, SandboxStore, SandboxStoreError};
use super::{Agent, AgentOperationDelivery, AgentOperationIntent, AgentStatus, QueuedMessageState};

pub(super) fn validate_settings_mutation(
    current: &Agent,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.agent;
    if current.conversation.settings == next.conversation.settings {
        return Ok(());
    }
    if super::agent_managed_context::valid_settings_confirmation(current, mutation) {
        return Ok(());
    }
    let Some(operation) = next.conversation.operation.as_ref() else {
        return Err(SandboxStoreError::Conflict);
    };
    let AgentOperationIntent::UpdateSettings { settings, previous } = &operation.intent else {
        return Err(SandboxStoreError::Conflict);
    };
    let admission =
        operation.state == AgentOperationDelivery::DispatchFenced
            && current.conversation.operation.as_ref().is_none_or(|prior| {
                !prior.blocks_dispatch() && prior.sequence < operation.sequence
            })
            && mutation.admission_guard.is_some()
            && current.status == AgentStatus::Ready
            && next.status == AgentStatus::Ready
            && current.work.is_settled()
            && current.conversation.active_turn.is_none()
            && current
                .conversation
                .queued_messages
                .iter()
                .all(|message| message.state == QueuedMessageState::Delivered)
            && current.conversation.preferences.title == next.conversation.preferences.title
            && if current.settings().system_prompt != next.settings().system_prompt {
                current.conversation.preferences.revision.checked_add(1)
                    == Some(next.conversation.preferences.revision)
            } else {
                current.conversation.preferences == next.conversation.preferences
            }
            && previous == &current.conversation.settings
            && next.conversation.settings.as_ref() == Some(settings);
    let rollback = current.conversation.preferences == next.conversation.preferences
        && operation.state == AgentOperationDelivery::PreWriteFailed
        && mutation.admission_guard.is_none()
        && current
            .conversation
            .operation
            .as_ref()
            .is_some_and(|prior| {
                prior.sequence == operation.sequence
                    && prior.intent == operation.intent
                    && prior.state == AgentOperationDelivery::DispatchFenced
            })
        && current.conversation.settings.as_ref() == Some(settings)
        && &next.conversation.settings == previous;
    if admission || rollback {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

enum SettingsWrite {
    Request(Option<super::AgentSettingsAuthorization>),
    Restore {
        owner: std::sync::Arc<crate::agent_ownership::Authority>,
        settings: super::AgentSettings,
    },
}

/// Both reads come from the same retained resource store.
pub trait SettingsInputStore: AgentStore + SandboxStore {}

impl<T: AgentStore + SandboxStore> SettingsInputStore for T {}

struct SettingsInputGuard {
    write: SettingsWrite,
    store: Arc<dyn SettingsInputStore>,
    target: super::AgentRuntimeTarget,
    sequence: u64,
}

// formal: no decision — Retain the original guarded settings request and its read handles.
pub fn settings_request_input_guard(
    authority: Option<super::AgentSettingsAuthorization>,
    store: Arc<dyn SettingsInputStore>,
    target: super::AgentRuntimeTarget,
    sequence: u64,
) -> impl layer3_adapter::ConversationInputGuard {
    SettingsInputGuard {
        write: SettingsWrite::Request(authority),
        store,
        target,
        sequence,
    }
}

// formal: no decision — Retain the exact settings replay owner, settings and original write target.
pub fn settings_restore_input_guard(
    owner: Arc<crate::agent_ownership::Authority>,
    settings: super::AgentSettings,
    store: Arc<dyn SettingsInputStore>,
    target: super::AgentRuntimeTarget,
    sequence: u64,
) -> impl layer3_adapter::ConversationInputGuard {
    SettingsInputGuard {
        write: SettingsWrite::Restore { owner, settings },
        store,
        target,
        sequence,
    }
}

#[async_trait::async_trait]
impl layer3_adapter::ConversationInputGuard for SettingsInputGuard {
    async fn check(&self) -> layer3_adapter::Result<()> {
        let refused = || {
            layer3_adapter::AdapterError::Unavailable(
                "agent settings authority changed before dispatch".into(),
            )
        };
        if let SettingsWrite::Request(Some(authority)) = &self.write {
            authority.current_snapshot().await.map_err(|_| refused())?;
        }
        let agent = self
            .store
            .get_agent(&self.target.agent_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let parent = self
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let valid = agent.status == AgentStatus::Ready
            && agent.requested_stop_reason.is_none()
            && agent.work.is_settled()
            && agent.conversation.conversation_id.as_ref() == Some(&self.target.conversation_id)
            && agent.conversation.runtime_generation == Some(self.target.runtime_generation)
            && agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|operation| {
                    operation.sequence == self.sequence
                        && match &self.write {
                            SettingsWrite::Request(_) => {
                                operation.state == AgentOperationDelivery::DispatchFenced
                                    && matches!(operation.intent, AgentOperationIntent::UpdateSettings { .. })
                            }
                            SettingsWrite::Restore { owner, settings } => {
                                owner.token.agent_id == agent.id
                                    && agent.conversation.active_turn.is_none()
                                    && agent.conversation.settings.as_ref() == Some(settings)
                                    && operation.runtime_generation == self.target.runtime_generation
                                    && operation.blocks_dispatch()
                                    && matches!(&operation.intent, AgentOperationIntent::UpdateSettings { settings: desired, .. } if desired == settings)
                            }
                        }
                })
            && parent.owner == agent.owner
            && parent.status == super::SandboxStatus::Active
            && parent.lifecycle.checkpoint_capture.is_none();
        if !valid {
            return Err(refused());
        }
        match &self.write {
            SettingsWrite::Request(Some(authority)) => {
                authority.current_snapshot().await.map_err(|_| refused())?;
            }
            SettingsWrite::Restore { owner, .. } => {
                use layer3_adapter::owner_protocol::TransportAuthority;
                owner.check().await?;
            }
            SettingsWrite::Request(None) => {}
        }
        Ok(())
    }
}
