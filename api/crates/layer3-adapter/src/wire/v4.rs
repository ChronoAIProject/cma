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
#[cfg(test)]
use serde::Serialize;

pub use cma_runtime_wire::wire::v4::agent_open::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    OpenAgentCompleteRequest, OpenAgentSignInNotice, PreparedAgentResources,
    ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt, ReadOpenAgentNoticeRequest,
};

pub use cma_runtime_wire::wire::v4::agent_open::{
    OpenAgentCompleteResponse, ReadOpenAgentNoticeResponse,
};

pub use cma_runtime_wire::wire::v4::{
    BootstrapPreparedRuntimeResponse, BootstrapRuntimeResponse, ControlResponse,
    InitializeWorkspaceResponse, InstallSkillResponse, PrepareAgentResourcesResponse,
    PurgeAgentSlotResponse, RemoveWorkspaceResponse, RestartAgentResponse,
    RestoreAndReopenBatchResponse, RotateCredentialResponse, StopAgentResponse,
};

#[cfg(test)]
mod tests;
