//! Contract-4 POST bodies and receipts for the runtime supervisor.
//!
//! The supervisor must compare the envelope's authority fence with current
//! authority before consulting the receipt ledger by the body's derived
//! `rt_op_id`. An old fence is an HTTP 409 even for a recorded operation.

mod agent_startup_access_tool;
pub use agent_startup_access_tool::AgentStartupAccessTool;

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use super::{FencedReceipt, FencedRequest};
use crate::stale_turn::StaleTurnTarget;
use crate::{
    AgentSkill, AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSlot, CommandReceipt,
    ConversationId, GithubCredentialRoute, HomeFile, HomeSymlink, RuntimeCredential,
    WorkspaceSource,
};

pub const BOOTSTRAP_RUNTIME_PATH: &str = "/runtime/bootstrap";
pub const BOOTSTRAP_PREPARED_RUNTIME_PATH: &str = "/runtime/bootstrap/prepared";
pub const INITIALIZE_WORKSPACE_PATH: &str = "/runtime/workspaces/initialize";
pub const REMOVE_WORKSPACE_PATH: &str = "/runtime/workspaces/remove";
pub const OPEN_AGENT_COMPLETE_PATH: &str = "/runtime/agents/open-complete";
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialPlan {
    pub value: RuntimeCredential,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_route: Option<GithubCredentialRoute>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandPlan {
    pub commands: Vec<String>,
    #[serde(rename = "timeout_s")]
    pub timeout_seconds: u64,
    #[serde(rename = "total_timeout_s")]
    pub total_timeout_seconds: u64,
    #[serde(rename = "output_limit")]
    pub output_limit_bytes: u32,
}

impl fmt::Debug for CommandPlan {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePlan {
    pub workspace_id: String,
    pub name: String,
    pub source: WorkspaceSource,
    pub clone_depth: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_connection_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishedWorkspace {
    pub workspace_id: String,
    pub name: String,
    pub path: String,
    pub resolved_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_commit: Option<String>,
}

pub type BootstrapRuntimeRequest = FencedRequest<BootstrapRuntimePayload>;
pub type BootstrapRuntimeResponse = FencedReceipt<BootstrapRuntimeReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapRuntimePayload {
    pub rt_op_id: String,
    pub credential: CredentialPlan,
    pub install: CommandPlan,
    pub default_workspace: WorkspacePlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapRuntimeReceipt {
    pub rt_op_id: String,
    pub default_workspace: PublishedWorkspace,
    pub install_commands: Vec<CommandReceipt>,
}

pub type BootstrapPreparedRuntimeRequest = FencedRequest<BootstrapPreparedRuntimePayload>;
pub type BootstrapPreparedRuntimeResponse = FencedReceipt<BootstrapPreparedRuntimeReceipt>;

/// Install an unowned native worker before its separate Workspace preparation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapPreparedRuntimePayload {
    pub rt_op_id: String,
    pub install: CommandPlan,
}

/// The durable installation proof that the prepared worker carries into adoption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapPreparedRuntimeReceipt {
    pub rt_op_id: String,
    pub install_request_sha256: String,
    pub install_commands: Vec<CommandReceipt>,
}

pub type InitializeWorkspaceRequest = FencedRequest<InitializeWorkspacePayload>;
pub type InitializeWorkspaceResponse = FencedReceipt<InitializeWorkspaceReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeWorkspaceReceipt {
    pub rt_op_id: String,
    pub workspace: PublishedWorkspace,
    pub setup_commands: Vec<CommandReceipt>,
}

/// The InitializeWorkspace response body for a settled staging discard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeWorkspaceFailureEvidence {
    pub rt_op_id: String,
    pub workspace_id: String,
    pub name: String,
    pub authority_fence: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum InitializeWorkspaceFailureResponse {
    #[serde(rename = "workspace_initialize_discarded")]
    Discarded(InitializeWorkspaceFailureEvidence),
}

pub const INITIALIZE_WORKSPACE_DISCARDED_STATUS: http::StatusCode =
    http::StatusCode::UNPROCESSABLE_ENTITY;

pub type RemoveWorkspaceRequest = FencedRequest<RemoveWorkspacePayload>;
pub type RemoveWorkspaceResponse = FencedReceipt<RemoveWorkspaceReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveWorkspacePayload {
    pub rt_op_id: String,
    pub workspace_id: String,
    pub name: String,
    pub agent_slots: Vec<AgentSlot>,
}

/// The workspace is already absent from its live path when this is issued.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResourcePlan {
    pub agent_id: AgentSlot,
    pub worktree: WorktreeTarget,
    pub base: String,
    #[serde(default)]
    pub files: Vec<HomeFile>,
    #[serde(default)]
    pub symlinks: Vec<HomeSymlink>,
    #[serde(default)]
    pub skills: Vec<AgentSkill>,
}

impl fmt::Debug for AgentResourcePlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentResourcePlan")
            .field("agent_id", &self.agent_id)
            .field("worktree", &self.worktree)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedAgentResources {
    pub agent_id: AgentSlot,
    pub worktree_path: String,
    pub branch: String,
    pub base_commit: String,
    pub home: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProcessPlan {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl fmt::Debug for AgentProcessPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentProcessPlan")
            .finish_non_exhaustive()
    }
}

pub type OpenAgentCompleteRequest = FencedRequest<OpenAgentCompletePayload>;
pub type OpenAgentCompleteResponse = FencedReceipt<OpenAgentCompleteReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAgentCompletePayload {
    pub rt_op_id: String,
    pub resources: AgentResourcePlan,
    pub launch: AgentProcessPlan,
}

/// Opening a new agent succeeds only with a conversation identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAgentCompleteReceipt {
    pub rt_op_id: String,
    pub resources: PreparedAgentResources,
    pub conversation_id: ConversationId,
}

pub type PurgeAgentSlotRequest = FencedRequest<PurgeAgentSlotPayload>;
pub type PurgeAgentSlotResponse = FencedReceipt<PurgeAgentSlotReceipt>;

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

pub type RestoreAndReopenBatchRequest = FencedRequest<RestoreAndReopenBatchPayload>;
pub type RestoreAndReopenBatchResponse = FencedReceipt<RestoreAndReopenBatchReceipt>;

/// Identifies the retired directory within its original retained home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedDirectoryTombstone {
    pub home_identity: String,
    pub incarnation_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// Op 1A applies owner credentials and home material to a prepared agent.
pub type PrepareAgentResourcesRequest = FencedRequest<PrepareAgentResourcesPayload>;
pub type PrepareAgentResourcesResponse = FencedReceipt<PrepareAgentResourcesReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

pub type RestartAgentRequest = FencedRequest<RestartAgentPayload>;
pub type RestartAgentResponse = FencedReceipt<RestartAgentReceipt>;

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

pub type StopAgentRequest = FencedRequest<StopAgentPayload>;
pub type StopAgentResponse = FencedReceipt<StopAgentReceipt>;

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

/// Submits a stop for an already accepted prompt using its admitted operation key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnStopRequest {
    pub rt_op_id: String,
    pub target: StaleTurnTarget,
}

pub type InstallSkillRequest = FencedRequest<InstallSkillPayload>;
pub type InstallSkillResponse = FencedReceipt<InstallSkillReceipt>;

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

pub type RotateCredentialRequest = FencedRequest<RotateCredentialPayload>;
pub type RotateCredentialResponse = FencedReceipt<RotateCredentialReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "t",
    content = "d",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ControlRequest {
    #[serde(rename = "prepare_agent_resources_v4")]
    PrepareAgentResources(Box<PrepareAgentResourcesRequest>),
    RestartAgent(RestartAgentRequest),
    StopAgent(StopAgentRequest),
    InstallSkill(InstallSkillRequest),
    RotateCredential(RotateCredentialRequest),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "t",
    content = "d",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ControlResponse {
    #[serde(rename = "prepare_agent_resources_v4")]
    PrepareAgentResources(PrepareAgentResourcesResponse),
    RestartAgent(RestartAgentResponse),
    StopAgent(StopAgentResponse),
    InstallSkill(InstallSkillResponse),
    RotateCredential(RotateCredentialResponse),
}

#[cfg(test)]
mod tests;
