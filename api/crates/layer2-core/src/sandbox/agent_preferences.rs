//! Mutable owner presentation and instruction preferences. Creation remains immutable.
use serde::{Deserialize, Serialize};

use super::{Agent, AgentLogKind, AgentOperationError, SandboxModelError};

/// Product-owned managed guidance can be kept separate from the editable owner
/// prompt without teaching the conversation adapter product-specific text.
pub trait AgentInstructionPolicy: Send + Sync {
    fn owner_prompt(&self, agent: &Agent) -> String;
    fn compose(&self, agent: &Agent, owner_prompt: &str) -> String;
    /// Instructions already pinned for this Agent supersede the deployment's
    /// default whenever maintenance refreshes its managed context.
    fn pinned_managed_guidance(&self, _agent: &Agent) -> Option<&'static str> {
        None
    }
}

pub struct UnmanagedInstructions;
impl AgentInstructionPolicy for UnmanagedInstructions {
    fn owner_prompt(&self, agent: &Agent) -> String {
        agent.system_prompt().to_owned()
    }
    fn compose(&self, _agent: &Agent, owner_prompt: &str) -> String {
        owner_prompt.to_owned()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub revision: u64,
}

impl AgentPreferences {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self
            .title
            .as_deref()
            .is_some_and(|title| !valid_title(title))
        {
            return Err(SandboxModelError::invalid_value("agent.preferences.title"));
        }
        Ok(())
    }
}

fn valid_title(title: &str) -> bool {
    !title.is_empty()
        && title.trim() == title
        && title.chars().count() <= 64
        && !title.chars().any(char::is_control)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentPreferencesUpdate {
    Title {
        expected_revision: u64,
        title: String,
    },
    SystemPrompt {
        expected_revision: u64,
        system_prompt: String,
    },
}
impl AgentPreferencesUpdate {
    pub fn expected_revision(&self) -> u64 {
        match self {
            Self::Title {
                expected_revision, ..
            }
            | Self::SystemPrompt {
                expected_revision, ..
            } => *expected_revision,
        }
    }
    pub fn validate(&self) -> Result<(), AgentOperationError> {
        let valid = match self {
            Self::Title { title, .. } => valid_title(title),
            Self::SystemPrompt { system_prompt, .. } => {
                system_prompt.len() <= 32 * 1024 && !system_prompt.contains('\0')
            }
        };
        if valid {
            Ok(())
        } else {
            Err(AgentOperationError::InvalidRequest(
                "invalid Agent preference".into(),
            ))
        }
    }
}

impl Agent {
    pub fn system_prompt(&self) -> &str {
        self.conversation
            .settings
            .as_ref()
            .and_then(|settings| settings.system_prompt.as_deref())
            .unwrap_or(&self.profile.content.system_prompt)
    }
}

pub(super) fn validate_preferences_mutation(
    current: &Agent,
    mutation: &super::store::AgentConversationMutation,
) -> Result<(), super::store::SandboxStoreError> {
    use super::store::SandboxStoreError;
    let next = &mutation.agent;
    let before = &current.conversation.preferences;
    let after = &next.conversation.preferences;
    if before == after {
        return Ok(());
    }
    if before.revision.checked_add(1) != Some(after.revision) || after.validate().is_err() {
        return Err(SandboxStoreError::Conflict);
    }
    let title_change = before.title != after.title;
    if title_change {
        let mut permitted = current.conversation.clone();
        permitted.preferences = after.clone();
        permitted.last_seq = next.conversation.last_seq;
        if permitted != next.conversation
            || current.status != next.status
            || mutation.admission_guard.is_none()
            || mutation.agent_logs
                != vec![AgentLogKind::TitleSet {
                    title: after.title.clone().ok_or(SandboxStoreError::Conflict)?,
                    source: "owner_override".into(),
                }]
        {
            return Err(SandboxStoreError::Conflict);
        }
    } else if current.settings().system_prompt == next.settings().system_prompt
        || mutation.admission_guard.is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
