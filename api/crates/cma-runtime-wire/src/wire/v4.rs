use crate::stale_turn::StaleTurnTarget;
use crate::{
    AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSlot, CommandReceipt, ConversationId,
    GithubCredentialRoute, RuntimeCredential, WorkspaceSource,
};
use serde::{Deserialize, Serialize};

use std::fmt;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
pub mod agent_open;
mod agent_startup_access_tool;
#[cfg(verus_keep_ghost)]
include!("startup_access_exports_spec.rs");
use super::FencedRequest;
pub use agent_open::*;
pub use agent_startup_access_tool::{AgentStartupAccessTool, StartupAccessToolRefusal};
pub const BOOTSTRAP_RUNTIME_PATH: &str = "/runtime/bootstrap";
pub const BOOTSTRAP_PREPARED_RUNTIME_PATH: &str = "/runtime/bootstrap/prepared";
pub const INITIALIZE_WORKSPACE_PATH: &str = "/runtime/workspaces/initialize";
pub const REMOVE_WORKSPACE_PATH: &str = "/runtime/workspaces/remove";
pub const OPEN_AGENT_COMPLETE_PATH: &str = "/runtime/agents/open-complete";
pub const OPEN_AGENT_NOTICE_PATH: &str = "/runtime/agents/open-notice";
pub const PURGE_AGENT_SLOT_PATH: &str = "/runtime/agents/{slot}/purge";
pub const RESTORE_AND_REOPEN_BATCH_PATH: &str = "/runtime/restore-reopen-batch";

/// Identifies the receiver selected for this attempt. A new receiver must be
/// verified independently before an already-issued operation is retried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeIdentity {
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
    pub boot_id: String,
}

/// Origin is immutable across retries. The current fence and receiver are
/// checked on every request, including completed receipt replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutationProvenance {
    pub originating_fence: u64,
    pub runtime: RuntimeIdentity,
    /// Canonical parent Workspace ID, required for a slot-scoped mutation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
}

/// The HTTP 409 body emitted when a request loses authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case", deny_unknown_fields)]
pub enum MutationRefusal {
    StaleFence { current_fence: u64 },
}

/// Credential installation is part of the enclosing mutation's receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CredentialPlan {
    pub value: RuntimeCredential,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub custody_generation: Option<u64>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub github_route: Option<GithubCredentialRoute>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandPlan {
    pub commands: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "timeout_s"))]
    pub timeout_seconds: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "total_timeout_s"))]
    pub total_timeout_seconds: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "output_limit"))]
    pub output_limit_bytes: u32,
}

impl fmt::Debug for CommandPlan {
    // formal: blocked — Render command count, deadlines and byte limit without command text. | formatting | std::fmt owns debug-struct formatting and writes. | v4::wire_diagnostics_preserve_retained_fields
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CommandPlan")
            .field("command_count", &self.commands.len())
            .field("timeout_seconds", &self.timeout_seconds)
            .field("total_timeout_seconds", &self.total_timeout_seconds)
            .field("output_limit_bytes", &self.output_limit_bytes)
            .finish()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspacePlan {
    pub workspace_id: String,
    pub name: String,
    pub source: WorkspaceSource,
    pub clone_depth: u32,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub repository_connection_id: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PublishedWorkspace {
    pub workspace_id: String,
    pub name: String,
    pub path: String,
    pub resolved_commit: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub source_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BootstrapRuntimePayload {
    pub rt_op_id: String,
    pub credential: CredentialPlan,
    pub install: CommandPlan,
    pub default_workspace: WorkspacePlan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BootstrapRuntimeReceipt {
    pub rt_op_id: String,
    pub default_workspace: PublishedWorkspace,
    pub install_commands: Vec<CommandReceipt>,
}

/// Install an unowned native worker before its separate Workspace preparation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BootstrapPreparedRuntimePayload {
    pub rt_op_id: String,
    pub install: CommandPlan,
}

/// The durable installation proof that the prepared worker carries into adoption.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BootstrapPreparedRuntimeReceipt {
    pub rt_op_id: String,
    pub install_request_sha256: String,
    pub install_commands: Vec<CommandReceipt>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct InitializeWorkspacePayload {
    pub rt_op_id: String,
    pub workspace: WorkspacePlan,
    pub setup: CommandPlan,
}

/// The last completed step in the operation's staging checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InitializeWorkspaceStage {
    Cloned,
    SetupDone,
    Published,
}

/// The resolved commit lets a retry verify the staged clone before reusing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeWorkspaceCheckpoint {
    pub rt_op_id: String,
    pub stage: InitializeWorkspaceStage,
    pub resolved_commit: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct InitializeWorkspaceReceipt {
    pub rt_op_id: String,
    pub workspace: PublishedWorkspace,
    pub setup_commands: Vec<CommandReceipt>,
}

/// The InitializeWorkspace response body for a settled staging discard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct InitializeWorkspaceFailureEvidence {
    pub rt_op_id: String,
    pub workspace_id: String,
    pub name: String,
    pub authority_fence: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "code"))]
pub enum InitializeWorkspaceFailureResponse {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(rename = "workspace_initialize_discarded")
    )]
    Discarded(InitializeWorkspaceFailureEvidence),
}

pub const INITIALIZE_WORKSPACE_DISCARDED_STATUS: http::StatusCode =
    http::StatusCode::UNPROCESSABLE_ENTITY;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename = "RemoveWorkspacePayload", deny_unknown_fields)
)]
pub struct RemoveWorkspacePayloadWithSlots<S> {
    pub rt_op_id: String,
    pub workspace_id: String,
    pub name: String,
    pub agent_slots: Vec<S>,
}

impl<S: fmt::Debug> fmt::Debug for RemoveWorkspacePayloadWithSlots<S> {
    // formal: blocked — The standard Formatter owns the diagnostic rendering. | removal_payload_preserves_concrete_empty_slots_and_wire_shape
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RemoveWorkspacePayload")
            .field("rt_op_id", &self.rt_op_id)
            .field("workspace_id", &self.workspace_id)
            .field("name", &self.name)
            .field("agent_slots", &self.agent_slots)
            .finish()
    }
}

/// The wire removal request carries Agent slot identifiers.
pub type RemoveWorkspacePayload = RemoveWorkspacePayloadWithSlots<AgentSlot>;

/// The workspace is already absent from its live path when this is issued.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RemoveWorkspaceReceipt {
    pub rt_op_id: String,
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeTarget {
    pub workspace: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurgeAgentSlotPayload {
    pub rt_op_id: String,
    /// Must match the slot in the route.
    pub slot: AgentSlot,
    /// Supplies the planned worktree if a partial open left no receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeTarget>,
}

/// An already absent slot yields the same successful receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurgeAgentSlotReceipt {
    pub rt_op_id: String,
    pub slot: AgentSlot,
}

/// Op 5 and batch restore both reopen the recorded conversation in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReopenAgent {
    pub agent_id: AgentSlot,
    pub conversation_id: ConversationId,
    pub cwd: String,
    pub home: String,
    pub launch: AgentProcessPlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reopened {
    pub agent_id: AgentSlot,
    pub conversation_id: ConversationId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFault {
    pub agent_id: AgentSlot,
    pub code: String,
    /// Bounded diagnostic suitable for the control plane to persist.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentReopenOutcome {
    Reopened(Reopened),
    AgentFault(AgentFault),
}

/// Identifies the retired directory within its original retained home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedDirectoryTombstone {
    pub home_identity: String,
    pub incarnation_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RestoreAndReopenBatchPayload {
    pub rt_op_id: String,
    pub credential: CredentialPlan,
    /// Retired directories for the supervisor to validate and remove
    /// before any agent is reopened.
    pub pending_dir_tombstones: Vec<RetainedDirectoryTombstone>,
    pub agents: Vec<ReopenAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreAndReopenBatchReceipt {
    pub rt_op_id: String,
    /// Exactly one outcome per requested agent, each identified by slot.
    pub agents: Vec<AgentReopenOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PrepareAgentResourcesPayload {
    pub rt_op_id: String,
    pub credential: CredentialPlan,
    pub resources: AgentResourcePlan,
    /// The conversation seeded by native preparation.
    pub conversation_id: ConversationId,
    pub launch: AgentProcessPlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareAgentResourcesReceipt {
    pub rt_op_id: String,
    pub resources: PreparedAgentResources,
    pub conversation_id: ConversationId,
    /// The output stream of the confirmed conversation on this runtime.
    pub output_stream_id: uuid::Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartAgentPayload {
    pub rt_op_id: String,
    pub agent: ReopenAgent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartAgentReceipt {
    pub rt_op_id: String,
    pub reopened: Reopened,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopAgentPayload {
    pub rt_op_id: String,
    pub slot: AgentSlot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopAgentReceipt {
    pub rt_op_id: String,
    pub slot: AgentSlot,
    pub live_processes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallSkillPayload {
    pub rt_op_id: String,
    pub install: AgentSkillInstallRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallSkillReceipt {
    pub rt_op_id: String,
    pub installed: AgentSkillInstallReceipt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RotateCredentialPayload {
    pub rt_op_id: String,
    pub credential: CredentialPlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateCredentialReceipt {
    pub rt_op_id: String,
    pub installed: bool,
}

/// Submits a stop for an already accepted prompt using its admitted operation key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnStopRequest {
    pub rt_op_id: String,
    pub target: StaleTurnTarget,
}

pub type BootstrapRuntimeRequest = FencedRequest<BootstrapRuntimePayload>;
pub type BootstrapPreparedRuntimeRequest = FencedRequest<BootstrapPreparedRuntimePayload>;
pub type InitializeWorkspaceRequest = FencedRequest<InitializeWorkspacePayload>;
pub type RemoveWorkspaceRequest = FencedRequest<RemoveWorkspacePayload>;
pub type PurgeAgentSlotRequest = FencedRequest<PurgeAgentSlotPayload>;
pub type RestoreAndReopenBatchRequest = FencedRequest<RestoreAndReopenBatchPayload>;
/// Op 1A applies owner credentials and home material to a prepared agent.
pub type PrepareAgentResourcesRequest = FencedRequest<PrepareAgentResourcesPayload>;
pub type RestartAgentRequest = FencedRequest<RestartAgentPayload>;
pub type StopAgentRequest = FencedRequest<StopAgentPayload>;
pub type InstallSkillRequest = FencedRequest<InstallSkillPayload>;
pub type RotateCredentialRequest = FencedRequest<RotateCredentialPayload>;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        tag = "t",
        content = "d",
        rename_all = "snake_case",
        deny_unknown_fields
    )
)]
pub enum ControlRequest {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "prepare_agent_resources_v4"))]
    PrepareAgentResources(Box<PrepareAgentResourcesRequest>),
    RestartAgent(RestartAgentRequest),
    StopAgent(StopAgentRequest),
    InstallSkill(InstallSkillRequest),
    RotateCredential(RotateCredentialRequest),
}

use super::FencedReceipt;

pub type BootstrapRuntimeResponse = FencedReceipt<BootstrapRuntimeReceipt>;
pub type BootstrapPreparedRuntimeResponse = FencedReceipt<BootstrapPreparedRuntimeReceipt>;
pub type InitializeWorkspaceResponse = FencedReceipt<InitializeWorkspaceReceipt>;
pub type RemoveWorkspaceResponse = FencedReceipt<RemoveWorkspaceReceipt>;
pub type PurgeAgentSlotResponse = FencedReceipt<PurgeAgentSlotReceipt>;
pub type RestoreAndReopenBatchResponse = FencedReceipt<RestoreAndReopenBatchReceipt>;
/// Op 1A acknowledges preparation of Agent resources.
pub type PrepareAgentResourcesResponse = FencedReceipt<PrepareAgentResourcesReceipt>;
pub type RestartAgentResponse = FencedReceipt<RestartAgentReceipt>;
pub type StopAgentResponse = FencedReceipt<StopAgentReceipt>;
pub type InstallSkillResponse = FencedReceipt<InstallSkillReceipt>;
pub type RotateCredentialResponse = FencedReceipt<RotateCredentialReceipt>;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        tag = "t",
        content = "d",
        rename_all = "snake_case",
        deny_unknown_fields
    )
)]
pub enum ControlResponse {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "prepare_agent_resources_v4"))]
    PrepareAgentResources(PrepareAgentResourcesResponse),
    RestartAgent(RestartAgentResponse),
    StopAgent(StopAgentResponse),
    InstallSkill(InstallSkillResponse),
    RotateCredential(RotateCredentialResponse),
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CredentialPlan { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CredentialPlan { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CommandPlan { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CommandPlan { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspacePlan { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspacePlan { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PublishedWorkspace { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PublishedWorkspace { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BootstrapRuntimePayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BootstrapRuntimePayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BootstrapRuntimeReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BootstrapRuntimeReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BootstrapPreparedRuntimePayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BootstrapPreparedRuntimePayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BootstrapPreparedRuntimeReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BootstrapPreparedRuntimeReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for InitializeWorkspacePayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for InitializeWorkspacePayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for InitializeWorkspaceReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for InitializeWorkspaceReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for InitializeWorkspaceFailureEvidence { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for InitializeWorkspaceFailureEvidence { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for InitializeWorkspaceFailureResponse { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for InitializeWorkspaceFailureResponse { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<S: serde::Serialize> serde::Serialize for RemoveWorkspacePayloadWithSlots<S> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, S: serde::Deserialize<'de>> serde::Deserialize<'de> for RemoveWorkspacePayloadWithSlots<S> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RemoveWorkspaceReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RemoveWorkspaceReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RestoreAndReopenBatchPayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RestoreAndReopenBatchPayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PrepareAgentResourcesPayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PrepareAgentResourcesPayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RotateCredentialPayload { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RotateCredentialPayload { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ControlRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ControlRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ControlResponse { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ControlResponse { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
