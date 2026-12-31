use serde::{Deserialize, Serialize};

use crate::profiles::{PermissionLevel, ThinkingEffort};

use crate::SandboxModelError;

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

    pub fn runtime_input(&self) -> cma_sandbox_contract::conversation::ConversationInput {
        use cma_runtime_wire::agent::{PermissionLevel as Permission, ReasoningEffort as Effort};
        cma_sandbox_contract::conversation::ConversationInput::Configure {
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
