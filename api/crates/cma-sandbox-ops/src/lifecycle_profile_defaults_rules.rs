//! Resolve the exact Agent lifecycle reasoning, permission, and model selections.

use crate::lifecycle_setup_rules::SetupBehavior;
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_profile_defaults_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleProfileModeError<'a> {
    Reasoning(&'a str),
    Permission(&'a str),
}

// Rule — Resolve supported explicit modes and the legacy or current defaults; return the original reasoning refusal before considering permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_profile_modes_rule(behavior, reasoning, permission, result)))]
pub fn lifecycle_profile_modes<'a>(
    behavior: SetupBehavior,
    reasoning: Option<&'a str>,
    permission: Option<&'a str>,
) -> Result<(ThinkingEffort, PermissionLevel), LifecycleProfileModeError<'a>> {
    use LifecycleProfileModeError::*;
    use PermissionLevel::*;
    use ThinkingEffort::*;

    let legacy = matches!(behavior, SetupBehavior::Legacy);
    let effort = match reasoning {
        None if legacy => Medium,
        None => High,
        Some(value) if value == "minimal" => Minimal,
        Some(value) if value == "low" => Low,
        Some(value) if value == "medium" => Medium,
        Some(value) if value == "high" => High,
        Some(value) if value == "x_high" => XHigh,
        Some(value) => return Err(Reasoning(value)),
    };
    let permission = match permission {
        None if legacy => Guarded,
        None => Autonomous,
        Some(value) if value == "guarded" => Guarded,
        Some(value) if value == "autonomous" => Autonomous,
        Some(value) => return Err(Permission(value)),
    };
    Ok((effort, permission))
}

// Rule — An explicitly supplied model is preserved. Only current profiles default to gpt-6.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_profile_model_rule(behavior, model, result)))]
pub fn lifecycle_profile_model(behavior: SetupBehavior, model: Option<&str>) -> Option<&str> {
    match model {
        Some(value) => Some(value),
        None if matches!(behavior, SetupBehavior::Legacy) => None,
        None => Some("gpt-6"),
    }
}
