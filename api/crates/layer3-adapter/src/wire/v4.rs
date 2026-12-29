//! Contract-4 POST bodies and receipts for the runtime supervisor.
//!
//! The supervisor must compare the envelope's authority fence with current
//! authority before consulting the receipt ledger by the body's derived
//! `rt_op_id`. An old fence is an HTTP 409 even for a recorded operation.

#[cfg(test)]
use crate::AgentSlot;
pub use cma_runtime_wire::wire::v4::{
    AgentFault, AgentReopenOutcome, BootstrapPreparedRuntimePayload,
    BootstrapPreparedRuntimeReceipt, BootstrapRuntimePayload, BootstrapRuntimeReceipt, CommandPlan,
    CredentialPlan, InitializeWorkspaceCheckpoint, InitializeWorkspaceFailureEvidence,
    InitializeWorkspaceFailureResponse, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
    InitializeWorkspaceStage, InstallSkillPayload, InstallSkillReceipt, MutationProvenance,
    MutationRefusal, PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt,
    PublishedWorkspace, PurgeAgentSlotPayload, PurgeAgentSlotReceipt, RemoveWorkspacePayload,
    RemoveWorkspaceReceipt, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
    RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt, RetainedDirectoryTombstone,
    RotateCredentialPayload, RotateCredentialReceipt, RuntimeIdentity, StopAgentPayload,
    StopAgentReceipt, WorkspacePlan, WorktreeTarget, BOOTSTRAP_PREPARED_RUNTIME_PATH,
    BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_DISCARDED_STATUS, INITIALIZE_WORKSPACE_PATH,
    OPEN_AGENT_COMPLETE_PATH, OPEN_AGENT_NOTICE_PATH, PURGE_AGENT_SLOT_PATH, REMOVE_WORKSPACE_PATH,
    RESTORE_AND_REOPEN_BATCH_PATH,
};

use serde::{Deserialize, Serialize};

use super::{FencedReceipt, FencedRequest};
use crate::stale_turn::StaleTurnTarget;

mod agent_open;
pub use agent_open::*;

pub type BootstrapRuntimeRequest = FencedRequest<BootstrapRuntimePayload>;
pub type BootstrapRuntimeResponse = FencedReceipt<BootstrapRuntimeReceipt>;
pub type BootstrapPreparedRuntimeRequest = FencedRequest<BootstrapPreparedRuntimePayload>;
pub type BootstrapPreparedRuntimeResponse = FencedReceipt<BootstrapPreparedRuntimeReceipt>;
pub type InitializeWorkspaceRequest = FencedRequest<InitializeWorkspacePayload>;
pub type InitializeWorkspaceResponse = FencedReceipt<InitializeWorkspaceReceipt>;
pub type RemoveWorkspaceRequest = FencedRequest<RemoveWorkspacePayload>;
pub type RemoveWorkspaceResponse = FencedReceipt<RemoveWorkspaceReceipt>;
pub type PurgeAgentSlotRequest = FencedRequest<PurgeAgentSlotPayload>;
pub type PurgeAgentSlotResponse = FencedReceipt<PurgeAgentSlotReceipt>;
pub type RestoreAndReopenBatchRequest = FencedRequest<RestoreAndReopenBatchPayload>;
pub type RestoreAndReopenBatchResponse = FencedReceipt<RestoreAndReopenBatchReceipt>;
/// Op 1A applies owner credentials and home material to a prepared agent.
pub type PrepareAgentResourcesRequest = FencedRequest<PrepareAgentResourcesPayload>;
pub type PrepareAgentResourcesResponse = FencedReceipt<PrepareAgentResourcesReceipt>;
pub type RestartAgentRequest = FencedRequest<RestartAgentPayload>;
pub type RestartAgentResponse = FencedReceipt<RestartAgentReceipt>;
pub type StopAgentRequest = FencedRequest<StopAgentPayload>;
pub type StopAgentResponse = FencedReceipt<StopAgentReceipt>;
/// Submits a stop for an already accepted prompt using its admitted operation key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleTurnStopRequest {
    pub rt_op_id: String,
    pub target: StaleTurnTarget,
}

pub type InstallSkillRequest = FencedRequest<InstallSkillPayload>;
pub type InstallSkillResponse = FencedReceipt<InstallSkillReceipt>;
pub type RotateCredentialRequest = FencedRequest<RotateCredentialPayload>;
pub type RotateCredentialResponse = FencedReceipt<RotateCredentialReceipt>;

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
