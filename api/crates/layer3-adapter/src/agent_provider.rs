use serde::{Deserialize, Serialize};

/// Closed selection of agent implementations registered by this adapter layer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProvider {
    #[default]
    Codex,
}

pub use cma_sandbox_contract::agent_provider::ModelConnectionServices;

impl AgentProvider {
    pub fn connection_services(self) -> ModelConnectionServices {
        match self {
            Self::Codex => crate::codex::CONNECTION_SERVICES,
        }
    }

    /// Provider-owned environment keys that a Sandbox profile may not override.
    pub fn reserved_environment_names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => crate::codex::RESERVED_ENVIRONMENT_NAMES,
        }
    }

    /// Catalog IDs reserved for skills supplied by the runtime.
    pub fn reserved_skill_ids() -> impl Iterator<Item = &'static str> {
        crate::codex::reserved_skill_ids()
    }
}

#[cfg(test)]
#[path = "agent_provider_tests.rs"]
mod tests;
