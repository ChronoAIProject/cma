use cma_types::AgentId;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Verified outcome of opening the original Agent and its Worktree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentStartupReady {
    pub agent_id: AgentId,
    pub effect_key: String,
    pub open_request_sha256: String,
    pub authority_fence: u64,
    pub runtime_generation: u64,
    pub conversation_id: String,
    pub worktree_path: String,
    pub worktree_branch: String,
    pub worktree_base_commit: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentId", transparent)]
struct StartupAgentIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentStartupReady", rename = "AgentStartupReady")]
struct AgentStartupReadyWire {
    #[serde(with = "StartupAgentIdWire")]
    agent_id: AgentId,
    effect_key: String,
    open_request_sha256: String,
    authority_fence: u64,
    runtime_generation: u64,
    conversation_id: String,
    worktree_path: String,
    worktree_branch: String,
    worktree_base_commit: String,
}

impl Serialize for AgentStartupReady {
    // formal: no decision — Retain the original field order and transparent Agent identifier.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentStartupReadyWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentStartupReady {
    // formal: no decision — Read the original Ready fields through the retained Serde representation.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentStartupReadyWire::deserialize(deserializer)
    }
}
