//! Choose between what the owner saved for an Agent and what its profile says.

use crate::agent_operation::AgentOperationKind;
use crate::agent_operation_delivery::AgentOperationDelivery;
use crate::profiles::{PermissionLevel, ThinkingEffort};
use crate::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

/// The settings that an Agent runs with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsView<'a> {
    pub model: &'a str,
    pub reasoning_effort: ThinkingEffort,
    pub permission_mode: PermissionLevel,
    pub system_prompt: Option<&'a str>,
}

/// The defaults that the published profile gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileDefaults<'a> {
    pub model: Option<&'a str>,
    pub reasoning_effort: ThinkingEffort,
    pub permission_mode: PermissionLevel,
}

// Rule — Saved settings replace the profile defaults as a whole. Without them the profile decides, with an empty model when it names none and no prompt of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(settings => ensures effective_settings_rule(saved, profile, settings)))]
pub fn effective_settings<'a>(
    saved: Option<SettingsView<'a>>,
    profile: ProfileDefaults<'a>,
) -> SettingsView<'a> {
    match saved {
        Some(settings) => settings,
        None => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_strlit(""); assert(""@ =~= Seq::<char>::empty()); }
            SettingsView {
                model: match profile.model {
                    Some(model) => model,
                    None => "",
                },
                reasoning_effort: profile.reasoning_effort,
                permission_mode: profile.permission_mode,
                system_prompt: None,
            }
        }
    }
}

// Rule — An empty model name leaves the choice to the runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures named_model_rule(model, named)))]
pub fn named_model(model: &str) -> Option<&str> {
    if model.as_bytes().is_empty() {
        None
    } else {
        Some(model)
    }
}

// Rule — A saved system prompt replaces the profile prompt, also when it is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(prompt => ensures effective_prompt_rule(saved, profile, prompt)))]
pub fn effective_prompt<'a>(saved: Option<&'a str>, profile: &'a str) -> &'a str {
    match saved {
        Some(prompt) => prompt,
        None => profile,
    }
}

// Rule — New settings wait while their own update still holds dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures settings_replay_rule(kind, state, waits)))]
pub fn settings_await_replay(kind: AgentOperationKind, state: AgentOperationDelivery) -> bool {
    matches!(
        retained_recovery(kind, state, ReplayEvidence::Pending),
        RecoveryAction::ReplaySettings
    )
}

// Rule — Managed context is sent again only while its own refresh still holds dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures context_replay_rule(kind, state, waits)))]
pub fn context_awaits_replay(kind: AgentOperationKind, state: AgentOperationDelivery) -> bool {
    matches!(
        retained_recovery(kind, state, ReplayEvidence::Pending),
        RecoveryAction::ReplayContext
    )
}
