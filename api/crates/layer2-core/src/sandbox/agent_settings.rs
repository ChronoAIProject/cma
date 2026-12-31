//! Owner-selected conversation settings, separate from immutable profile material.

use serde::{Deserialize, Serialize};

use crate::profiles::{PermissionLevel, ThinkingEffort};
use super::{Agent, SandboxModelError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSettings {
    pub model: String,
    pub reasoning_effort: ThinkingEffort,
    pub permission_mode: PermissionLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

impl AgentSettings {
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self.model.is_empty()
            || self.model.len() > 256
            || self.model.trim() != self.model
            || self.model.chars().any(char::is_control)
        {
            return Err(SandboxModelError::invalid_value("agent.settings.model"));
        }
        if self
            .system_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.len() > 32 * 1024 || prompt.contains('\0'))
        {
            return Err(SandboxModelError::invalid_value(
                "agent.settings.system_prompt",
            ));
        }
        Ok(())
    }

    pub fn runtime_input(&self) -> layer3_adapter::ConversationInput {
        use layer3_adapter::{PermissionLevel as Permission, ReasoningEffort as Effort};
        layer3_adapter::ConversationInput::Configure {
            model: self.model.clone(),
            system_prompt: self.system_prompt.clone(),
            reasoning_effort: match self.reasoning_effort {
                ThinkingEffort::Minimal => Effort::Minimal,
                ThinkingEffort::Low => Effort::Low,
                ThinkingEffort::Medium => Effort::Medium,
                ThinkingEffort::High => Effort::High,
                ThinkingEffort::XHigh => Effort::XHigh,
            },
            permission: match self.permission_mode {
                PermissionLevel::Guarded => Permission::Guarded,
                PermissionLevel::Autonomous => Permission::Autonomous,
            },
        }
    }
}

impl Agent {
    pub fn selected_model(&self) -> Option<String> {
        let model = self.settings().model;
        (!model.is_empty()).then_some(model)
    }

    pub fn settings(&self) -> AgentSettings {
        self.conversation
            .settings
            .clone()
            .unwrap_or_else(|| AgentSettings {
                // Legacy profiles may defer model choice to the runtime. Empty model
                // accurately represents that state; updates always name an exact model.
                model: self.profile.content.model.clone().unwrap_or_default(),
                reasoning_effort: self.profile.content.thinking_effort,
                permission_mode: self.profile.content.permission_level,
                system_prompt: None,
            })
    }

    pub fn settings_pending(&self) -> bool {
        use super::retained_operation_recovery::{
            retained_recovery, RecoveryAction, ReplayEvidence,
        };
        self.conversation.operation.as_ref().is_some_and(|op| {
            matches!(
                retained_recovery(op.intent.kind(), op.state, ReplayEvidence::Pending),
                RecoveryAction::ReplaySettings
            )
        })
    }
}
