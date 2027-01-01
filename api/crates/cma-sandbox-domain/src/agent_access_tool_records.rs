use cma_types::{AgentId, SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::agent_access_records::AgentAccessError;
use crate::provenance_records::AgentCreationProvenance;
use crate::runtime_binding::RuntimeBinding;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod proposal;
use proposal::access_proposal_valid;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentAccessRequester {
    pub agent_id: AgentId,
    pub owner: SubjectId,
    pub sandbox_id: SandboxId,
    pub conversation: String,
    pub runtime: RuntimeBinding,
    pub creation: AgentCreationProvenance,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentAccessProposal {
    pub request_key: String,
    /// A distinct owner-consent attempt after this request failed. Replays of
    /// the original key continue to return the original immutable outcome.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub retry_of: Option<String>,
    pub services: Vec<String>,
    pub reason: String,
}

impl AgentAccessProposal {
    // formal: core — Pass the whole proposal and return the fixed refusal. | agent_access_tool_records::proposal::access_proposal_valid
    pub fn validate(&self) -> Result<(), AgentAccessError> {
        access_proposal_valid(self)
            .then_some(())
            .ok_or(AgentAccessError::Invalid)
    }
}
