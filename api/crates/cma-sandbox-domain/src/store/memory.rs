//! Sandbox data held inside the caller's shared in-memory transaction.

use std::collections::{BTreeMap, HashMap};

use cma_types::{AgentId, SandboxId, SubjectId};

use crate::quota::SandboxQuotaOverride;

mod sessions;

/// The caller clones and commits this state with the other transaction records.
#[derive(Clone, Default)]
pub struct MemoryState {
    pub runtime_loss_images: HashMap<SandboxId, (String, String)>,
    pub sandbox_quotas: HashMap<SubjectId, SandboxQuotaOverride>,
    pub agent_reuse_bindings: HashMap<(SubjectId, String), (AgentId, String)>,
    pub sandbox_sessions: BTreeMap<(SandboxId, String), String>,
}
