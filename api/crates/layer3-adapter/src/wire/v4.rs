//! Contract-4 POST bodies and receipts for the runtime supervisor.
//!
//! The supervisor must compare the envelope's authority fence with current
//! authority before consulting the receipt ledger by the body's derived
//! `rt_op_id`. An old fence is an HTTP 409 even for a recorded operation.

#[cfg(test)]
use crate::{wire::FencedRequest, AgentSlot};
pub use cma_runtime_wire::wire::v4::{
    AgentFault, AgentReopenOutcome, BootstrapPreparedRuntimePayload,
    BootstrapPreparedRuntimeReceipt, BootstrapPreparedRuntimeRequest, BootstrapRuntimePayload,
    BootstrapRuntimeReceipt, BootstrapRuntimeRequest, CommandPlan, ControlRequest, CredentialPlan,
    InitializeWorkspaceCheckpoint, InitializeWorkspaceFailureEvidence,
    InitializeWorkspaceFailureResponse, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
    InitializeWorkspaceRequest, InitializeWorkspaceStage, InstallSkillPayload, InstallSkillReceipt,
    InstallSkillRequest, MutationProvenance, MutationRefusal, PrepareAgentResourcesPayload,
    PrepareAgentResourcesReceipt, PrepareAgentResourcesRequest, PublishedWorkspace,
    PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest, RemoveWorkspacePayload,
    RemoveWorkspaceReceipt, RemoveWorkspaceRequest, ReopenAgent, Reopened, RestartAgentPayload,
    RestartAgentReceipt, RestartAgentRequest, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest, RetainedDirectoryTombstone,
    RotateCredentialPayload, RotateCredentialReceipt, RotateCredentialRequest, RuntimeIdentity,
    StaleTurnStopRequest, StopAgentPayload, StopAgentReceipt, StopAgentRequest, WorkspacePlan,
    WorktreeTarget, BOOTSTRAP_PREPARED_RUNTIME_PATH, BOOTSTRAP_RUNTIME_PATH,
    INITIALIZE_WORKSPACE_DISCARDED_STATUS, INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH,
    OPEN_AGENT_NOTICE_PATH, PURGE_AGENT_SLOT_PATH, REMOVE_WORKSPACE_PATH,
    RESTORE_AND_REOPEN_BATCH_PATH,
};

use serde::{Deserialize, Serialize};

use super::FencedReceipt;

mod agent_open;
pub use agent_open::*;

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
