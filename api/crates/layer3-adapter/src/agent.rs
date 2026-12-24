pub use cma_runtime_wire::agent::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentHomeRequest, AgentLaunch,
    AgentOpenRequest, AgentSkill, AgentSlot, ConversationSnapshot, HomeFile, HomeSymlink,
    PermissionLevel, ReasoningEffort, RuntimeOptions, ThinkingEffort,
};

use serde::{Deserialize, Serialize};

/// Immutable public profile material, fetched by the control plane. No credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillArchive {
    pub sha256: String,
    pub bytes: Vec<u8>,
}
use sha2::{Digest, Sha256};

impl SkillArchive {
    pub fn validate(&self) -> crate::Result<()> {
        if self.bytes.is_empty()
            || self.bytes.len() > 64 * 1024 * 1024
            || self.sha256 != format!("{:x}", Sha256::digest(&self.bytes))
        {
            return Err(crate::AdapterError::Rejected(
                "skill archive size or digest is invalid".into(),
            ));
        }
        Ok(())
    }
}
