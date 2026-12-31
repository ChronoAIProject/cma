//! Validate the model and prompt carried by a retained Agent settings value.

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_settings_validation_spec.rs");

// Rule — Require a nonempty model name of at most 256 UTF-8 bytes without edge whitespace or control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_settings_model_rule(model, valid)))]
pub fn valid_agent_settings_model(model: &str) -> bool {
    let mut chars = model.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && model.as_bytes().len() <= 256
        && model.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == settings_model_scalar(scalar)))]
            |scalar: char| {
                // Unicode General Category Cc, used by Rust char::is_control.
                let code = scalar as u32;
                code >= 32 && (code < 127 || code > 159)
            },
        )
}

// Rule — A supplied prompt is at most 32 KiB in UTF-8 and cannot contain a NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_settings_prompt_rule(prompt, valid)))]
pub fn valid_agent_settings_prompt(prompt: &str) -> bool {
    let bytes = prompt.as_bytes();
    bytes.len() <= 32 * 1024
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(nonzero: bool => ensures nonzero == (*byte != 0)))]
            |byte| *byte != 0,
        )
}

// Rule — A model error takes precedence over a prompt error, and an absent prompt is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_settings_validation_rule(model, prompt, result)))]
pub fn validate_agent_settings(model: &str, prompt: Option<&str>) -> Result<(), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent.settings.model");
        reveal_strlit("agent.settings.system_prompt");
    }
    if !valid_agent_settings_model(model) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.settings.model",
        });
    }
    if let Some(prompt) = prompt {
        if !valid_agent_settings_prompt(prompt) {
            return Err(SandboxModelError::InvalidValue {
                field: "agent.settings.system_prompt",
            });
        }
    }
    Ok(())
}
