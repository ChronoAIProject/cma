use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_spec.rs");

/// CMA owns agent affinity. Gateway conversation identifiers remain transport context.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SessionAffinity {
    #[default]
    Conversation,
    SourceUser,
}

impl SessionAffinity {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_default_affinity_rule(*self, result)))]
    pub fn is_default(&self) -> bool {
        matches!(self, Self::Conversation)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_queue_lifetime_rule(seconds, result)))]
pub fn valid_queue_lifetime(seconds: Option<u32>) -> bool {
    match seconds {
        Some(seconds) => (1..=86_400).contains(&seconds),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_effective_queue_rule(seconds, result)))]
pub fn effective_binding_queue_lifetime(seconds: Option<u32>) -> u32 {
    seconds.unwrap_or(300)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_configuration_digest_rule(configuration, legacy, result)))]
pub fn retained_configuration_digest<'a>(
    configuration: Option<&'a str>,
    legacy: &'a str,
) -> &'a str {
    configuration.unwrap_or(legacy)
}
