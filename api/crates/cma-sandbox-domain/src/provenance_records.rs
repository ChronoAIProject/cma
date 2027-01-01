use cma_types::resource_access::{ResourceActor, ResourceOwner};
use cma_types::{AgentId, SandboxId, WorkspaceId, WorktreeId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod comparison;
pub use comparison::same_agent_creation_provenance;

#[cfg(verus_keep_ghost)]
include!("provenance_records_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("provenance_records_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentOrigin {
    Manual,
    Lifecycle {
        operation_id: String,
    },
    WorkspaceProfile {
        index: u16,
    },
    Trigger {
        trigger_id: String,
        launch_id: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentCreationOrigin {
    Manual,
    Trigger {
        trigger_id: String,
        launch_id: String,
        launching_actor: Option<ResourceActor>,
    },
    ChannelBridge {
        bridge_id: String,
        partition_id: String,
        generation: u64,
        source_reference: String,
    },
    LegacyUnknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentCreationCategory {
    Manual,
    Trigger,
    ChannelBridge,
    LegacyUnknown,
}

impl AgentCreationOrigin {
    // Rule — The category of an Agent is the kind of its creation origin.
    #[cfg_attr(verus_keep_ghost, verus_spec(category => ensures creation_category_rule(*self, category)))]
    pub fn category(&self) -> AgentCreationCategory {
        match self {
            Self::Manual => AgentCreationCategory::Manual,
            Self::Trigger { .. } => AgentCreationCategory::Trigger,
            Self::ChannelBridge { .. } => AgentCreationCategory::ChannelBridge,
            Self::LegacyUnknown => AgentCreationCategory::LegacyUnknown,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentCreationProvenance {
    pub schema_version: u16,
    pub agent_id: AgentId,
    pub agent_created_at: String,
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: String,
    pub workspace_id: WorkspaceId,
    pub worktree_id: WorktreeId,
    pub owner: ResourceOwner,
    pub creation_origin: AgentCreationOrigin,
    /// None means no creating principal was captured; never infer one from owner.
    pub created_by: Option<ResourceActor>,
    /// Retain the original provisioning category independently of later usage.
    pub provisioning_origin: AgentOrigin,
    pub creation_fingerprint: String,
}
