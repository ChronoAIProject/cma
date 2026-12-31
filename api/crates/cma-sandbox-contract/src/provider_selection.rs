use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PUBLIC_CODEX_SERVICE: &str = "chrono-llm-public";
/// An internal connection requirement, never an AgentKey service grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CODEX_SUBSCRIPTION_CONNECTION: &str = "cma:codex-subscription";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CONNECTION_SERVICES: ModelConnectionServices = ModelConnectionServices {
    managed: PUBLIC_CODEX_SERVICE,
    legacy_managed: "chrono-llm",
    subscription: CODEX_SUBSCRIPTION_CONNECTION,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HOME_ENVIRONMENT_NAME: &str = "CODEX_HOME";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MANAGED_PROXY_ENVIRONMENT_NAME: &str = "CMA_MODEL_PROXY_PLACEHOLDER";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RESERVED_ENVIRONMENT_NAMES: [&str; 2] =
    [HOME_ENVIRONMENT_NAME, MANAGED_PROXY_ENVIRONMENT_NAME];

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NYXID_SKILL_ID: &str = "nyxid";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ORNN_MANUAL_SKILL_ID: &str = "ornn-agent-manual-cli";

/// Closed selection of agent implementations registered by this adapter layer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentProvider {
    #[default]
    Codex,
}

use crate::agent_provider::ModelConnectionServices;

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl AgentProvider {
    // Rule — Keep the public, historical and subscription service identifiers distinct and ordered.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_connections(self, result)))]
    pub fn connection_services(self) -> ModelConnectionServices {
        match self {
            Self::Codex => CONNECTION_SERVICES,
        }
    }

    /// Provider-owned environment keys that a Sandbox profile may not override.
    // Rule — Reserve both provider-owned environment keys with the Home key first.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_environment(self, result)))]
    pub fn reserved_environment_names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &RESERVED_ENVIRONMENT_NAMES,
        }
    }

    /// Catalog IDs reserved for skills supplied by the runtime.
    // formal: core — The standard array iterator yields each entry of the proved array in index order. | provider_selection::AgentProvider::reserved_skill_array
    pub fn reserved_skill_ids() -> impl Iterator<Item = &'static str> {
        Self::reserved_skill_array().into_iter()
    }

    // Rule — Reserve precisely the two catalog skill IDs in runtime order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_skills(result)))]
    pub fn reserved_skill_array() -> [&'static str; 2] {
        [NYXID_SKILL_ID, ORNN_MANUAL_SKILL_ID]
    }
}

// formal: core — Return the original provider-reserved skill IDs. | provider_selection::AgentProvider::reserved_skill_array
pub fn reserved_skill_values() -> [&'static str; 2] {
    AgentProvider::reserved_skill_array()
}

#[cfg(test)]
#[path = "agent_provider_tests.rs"]
mod tests;
