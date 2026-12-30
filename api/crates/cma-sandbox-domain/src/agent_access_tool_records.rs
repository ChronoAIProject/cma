use cma_types::{AgentId, SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::agent_access_records::AgentAccessError;
use crate::provenance_records::AgentCreationProvenance;
use crate::runtime_binding::RuntimeBinding;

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
    pub fn validate(&self) -> Result<(), AgentAccessError> {
        crate::validate_access_services(&self.services, AgentAccessError::Invalid)?;
        if self.request_key.is_empty()
            || self.retry_of.as_ref().is_some_and(|id| {
                id.len() != 68
                    || !id.starts_with("aar_")
                    || !id[4..]
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
            || self.request_key.len() > 128
            || !self.request_key.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':')
            })
            || self.reason.trim().is_empty()
            || self.reason.len() > 2048
            || self
                .reason
                .chars()
                .any(|value| value.is_control() && value != '\n' && value != '\t')
            || self
                .services
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != self.services.len()
        {
            return Err(AgentAccessError::Invalid);
        }
        Ok(())
    }
}
