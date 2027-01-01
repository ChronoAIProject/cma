use cma_runtime_wire::agent::{
    PermissionLevel as RuntimePermission, ReasoningEffort as RuntimeEffort,
};
use serde::{Deserialize, Serialize};

use crate::profiles::{PermissionLevel, ThinkingEffort};

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_setting_record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentSettings {
    pub model: String,
    pub reasoning_effort: ThinkingEffort,
    pub permission_mode: PermissionLevel,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub system_prompt: Option<String>,
}

impl PartialEq for AgentSettings {
    // formal: core — Compare the actual saved settings through same_agent_settings. | agent_setting_record::same_agent_settings
    fn eq(&self, other: &Self) -> bool {
        same_agent_settings(self, other)
    }
}

// Rule — A retained settings record matches exactly when its model, reasoning, permission and optional system prompt agree.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_agent_settings_rule(left, right, equal)))]
pub fn same_agent_settings(left: &AgentSettings, right: &AgentSettings) -> bool {
    left.model.as_str() == right.model.as_str()
        && left.reasoning_effort as u8 == right.reasoning_effort as u8
        && left.permission_mode as u8 == right.permission_mode as u8
        && match (&left.system_prompt, &right.system_prompt) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

impl AgentSettings {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_settings_validation_rule(self, result)))]
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_strlit("agent.settings.model");
            reveal_strlit("agent.settings.system_prompt");
        }
        if !valid_agent_settings_model(self.model.as_str()) {
            return Err(SandboxModelError::InvalidValue {
                field: "agent.settings.model",
            });
        }
        if let Some(prompt) = &self.system_prompt {
            if !valid_agent_settings_prompt(prompt.as_str()) {
                return Err(SandboxModelError::InvalidValue {
                    field: "agent.settings.system_prompt",
                });
            }
        }
        Ok(())
    }

    // formal: core — Pass the saved effort and permission, and copy the model and the prompt. | agent_setting_record::runtime_choices
    pub fn runtime_input(&self) -> cma_sandbox_contract::conversation::ConversationInput {
        let (reasoning_effort, permission) =
            runtime_choices(self.reasoning_effort, self.permission_mode);
        cma_sandbox_contract::conversation::ConversationInput::Configure {
            model: self.model.clone(),
            system_prompt: self.system_prompt.clone(),
            reasoning_effort,
            permission,
        }
    }
}

// Rule — The runtime gets exactly the saved effort and the saved permission.
#[cfg_attr(verus_keep_ghost, verus_spec(choices => ensures runtime_choices_rule(effort, permission, choices)))]
pub fn runtime_choices(
    effort: ThinkingEffort,
    permission: PermissionLevel,
) -> (RuntimeEffort, RuntimePermission) {
    let effort = match effort {
        ThinkingEffort::Minimal => RuntimeEffort::Minimal,
        ThinkingEffort::Low => RuntimeEffort::Low,
        ThinkingEffort::Medium => RuntimeEffort::Medium,
        ThinkingEffort::High => RuntimeEffort::High,
        ThinkingEffort::XHigh => RuntimeEffort::XHigh,
    };
    let permission = match permission {
        PermissionLevel::Guarded => RuntimePermission::Guarded,
        PermissionLevel::Autonomous => RuntimePermission::Autonomous,
    };
    (effort, permission)
}

/// A model name has bounded retained text with no edge whitespace or control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_settings_model_rule(model, valid)))]
pub fn valid_agent_settings_model(model: &str) -> bool {
    let mut chars = model.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && crate::turn_timeout::approval_checks::identifier(model, 256)
}

/// A supplied system prompt is bounded by its bytes and cannot contain a NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_settings_prompt_rule(prompt, valid)))]
pub fn valid_agent_settings_prompt(prompt: &str) -> bool {
    let bytes = prompt.as_bytes();
    bytes.len() <= 32 * 1024 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(nonzero: bool => ensures nonzero == (*byte != 0)))]
        |byte| *byte != 0,
    )
}
