use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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

impl AgentProvider {
    #[cfg_attr(verus_keep_ghost, verus_spec(routes => ensures provider_connection_service_rule(routes)))]
    pub fn connection_services(self) -> ModelConnectionServices {
        match self {
            Self::Codex => CONNECTION_SERVICES,
        }
    }

    /// Provider-owned environment keys that a Sandbox profile may not override.
    #[cfg_attr(verus_keep_ghost, verus_spec(names => ensures provider_environment_rule(names@)))]
    pub fn reserved_environment_names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => RESERVED_ENVIRONMENT_NAMES.as_slice(),
        }
    }

    /// Catalog IDs reserved for skills supplied by the runtime.
    // formal: core — Iterate the two exact provider-owned catalog IDs in order. | provider_selection::reserved_skill_values
    pub fn reserved_skill_ids() -> impl Iterator<Item = &'static str> {
        reserved_skill_values().into_iter()
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures provider_skill_ids_rule(names)))]
pub fn reserved_skill_values() -> [&'static str; 2] {
    [NYXID_SKILL_ID, ORNN_MANUAL_SKILL_ID]
}

#[cfg(test)]
#[path = "agent_provider_tests.rs"]
mod tests;
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentProvider { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentProvider { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
