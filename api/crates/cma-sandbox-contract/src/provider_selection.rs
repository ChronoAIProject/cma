use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub const PUBLIC_CODEX_SERVICE: &str = "chrono-llm-public";
/// An internal connection requirement, never an AgentKey service grant.
pub const CODEX_SUBSCRIPTION_CONNECTION: &str = "cma:codex-subscription";
pub const CONNECTION_SERVICES: ModelConnectionServices = ModelConnectionServices {
    managed: PUBLIC_CODEX_SERVICE,
    legacy_managed: "chrono-llm",
    subscription: CODEX_SUBSCRIPTION_CONNECTION,
};

pub const HOME_ENVIRONMENT_NAME: &str = "CODEX_HOME";
pub const MANAGED_PROXY_ENVIRONMENT_NAME: &str = "CMA_MODEL_PROXY_PLACEHOLDER";
const RESERVED_ENVIRONMENT_NAMES: &[&str] =
    &[HOME_ENVIRONMENT_NAME, MANAGED_PROXY_ENVIRONMENT_NAME];

pub const NYXID_SKILL_ID: &str = "nyxid";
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

impl AgentProvider {
    pub fn connection_services(self) -> ModelConnectionServices {
        match self {
            Self::Codex => CONNECTION_SERVICES,
        }
    }

    /// Provider-owned environment keys that a Sandbox profile may not override.
    pub fn reserved_environment_names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => RESERVED_ENVIRONMENT_NAMES,
        }
    }

    /// Catalog IDs reserved for skills supplied by the runtime.
    pub fn reserved_skill_ids() -> impl Iterator<Item = &'static str> {
        [NYXID_SKILL_ID, ORNN_MANUAL_SKILL_ID].into_iter()
    }
}

#[cfg(test)]
#[path = "agent_provider_tests.rs"]
mod tests;
