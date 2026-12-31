use cma_types::{AgentId, SandboxId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_log_records::AgentLogEntry;
use crate::status::AgentStatus;
use crate::typed_failure::TypedFailure;

pub const MAX_DURABLE_AGENT_MESSAGE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<SandboxId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<AgentStatus>,
}

impl AgentListQuery {
    // formal: core — Compare the three retained filters with the corresponding observed fields. | agent_read_filter::agent_list_filter
    pub fn matches(
        &self,
        sandbox_id: &SandboxId,
        workspace_id: &WorkspaceId,
        status: AgentStatus,
    ) -> bool {
        crate::agent_read_filter::agent_list_filter(
            self.sandbox_id.as_ref(),
            self.workspace_id.as_ref(),
            self.status,
            sandbox_id,
            workspace_id,
            status,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentTurnOutcome {
    Active,
    Completed { at: String },
    Failed { at: String, failure: TypedFailure },
    Interrupted { at: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTranscriptMessage {
    pub sequence: u64,
    pub role: AgentTranscriptRole,
    pub content: String,
    pub appended_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTranscriptRole {
    Owner,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentTurnUsage {
    pub turn_sequence: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "AgentTurnOutcome",
    rename = "AgentTurnOutcome",
    tag = "type",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum AgentTurnOutcomeWire {
    Active,
    Completed { at: String },
    Failed { at: String, failure: TypedFailure },
    Interrupted { at: String },
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "AgentTranscriptRole",
    rename = "AgentTranscriptRole",
    rename_all = "snake_case"
)]
enum AgentTranscriptRoleWire {
    Owner,
    Agent,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "AgentTurnUsage",
    rename = "AgentTurnUsage",
    deny_unknown_fields
)]
struct AgentTurnUsageWire {
    turn_sequence: u64,
    input_tokens: u64,
    output_tokens: u64,
}

impl Serialize for AgentTranscriptRole {
    // formal: no decision — Serialize the existing retained representation through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentTranscriptRoleWire::serialize(self, serializer)
    }
}
impl<'de> Deserialize<'de> for AgentTranscriptRole {
    // formal: no decision — Deserialize the existing retained representation through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentTranscriptRoleWire::deserialize(deserializer)
    }
}
impl Serialize for AgentTurnUsage {
    // formal: no decision — Serialize the existing retained representation through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentTurnUsageWire::serialize(self, serializer)
    }
}
impl<'de> Deserialize<'de> for AgentTurnUsage {
    // formal: no decision — Deserialize the existing retained representation through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentTurnUsageWire::deserialize(deserializer)
    }
}
impl Serialize for AgentTurnOutcome {
    // formal: no decision — Serialize the existing retained representation through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentTurnOutcomeWire::serialize(self, serializer)
    }
}
impl<'de> Deserialize<'de> for AgentTurnOutcome {
    // formal: no decision — Deserialize the existing retained representation through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentTurnOutcomeWire::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_turn: Option<AgentTurnUsage>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_used: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxResourceReading {
    pub uptime_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_usage_usec: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes_limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes_peak: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_permille: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling_hits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocation_failures: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kills: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResourceReading {
    pub agent_id: AgentId,
    pub sandbox_id: SandboxId,
    pub reading: SandboxResourceReading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct AgentUpdateOutcome {
    pub appended: Vec<AgentLogEntry>,
    pub turn_closed: bool,
}
