//! Shared runtime control wire types.
//!
//! Layer 4 consumes these shapes. This crate defines and serializes them,
//! while the supervisor owns filesystem and process behavior.

use serde::{Deserialize, Serialize};

use crate::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentLaunch, AgentSlot,
    CheckpointHoldReceipt, CheckpointHoldRequest, CheckpointReceipt, CheckpointRequest,
    CheckpointWriterResumeReceipt, CheckpointWriterResumeRequest, ConversationSnapshot,
    CredentialFrame, InstallReceipt, InstallRequest, ResourceReading, RestoreBootstrapReceipt,
    RestoreBootstrapRequest, RestoreRequest, SetupReceipt, WorkspaceReceipt,
    WorkspaceRemoveReceipt, WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest,
    WorktreeReceipt, WorktreeRef, WorktreeRemoveReceipt, WorktreeRequest,
};

/// Opt in to the additive Agent resource capability in RuntimeStatus responses.
/// Old runtimes ignore Accept and retain their original request/response shape.
pub const AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.agent-skill-upgrade-status.v1+json";

pub const AGENT_RESOURCES_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.agent-resources-status+json";

pub const AGENT_COMPUTER_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.agent-computer-status+json";

pub const AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.agent-process-restart-status.v1+json";
pub const GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.github-credential-route-status.v1+json";
pub const GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.github-repository-scope-status.v1+json";

/// A stable reference to one agent slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRef {
    pub agent_id: AgentSlot,
}

/// A runtime mutation paired with the caller's monotonic lifecycle authority.
///
/// The fence is transport authority, not part of the immutable request digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FencedRequest<T> {
    pub authority_fence: u64,
    pub request: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_runtime: Option<crate::AgentRestartRuntime>,
}

impl<T> FencedRequest<T> {
    pub fn new(authority_fence: u64, request: T) -> Self {
        Self {
            authority_fence,
            request,
            restart_runtime: None,
        }
    }
}

/// A mutation receipt acknowledging the exact authority fence that executed it.
///
/// Layer 4 stores only the inner receipt, allowing an exact replay at a newer
/// fence to acknowledge that newer authority without changing operation identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FencedReceipt<T> {
    pub authority_fence: u64,
    pub receipt: T,
}

impl<T> FencedReceipt<T> {
    pub fn new(authority_fence: u64, receipt: T) -> Self {
        Self {
            authority_fence,
            receipt,
        }
    }
}

/// Two ordered resource operations retain their original identities and receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResourcesPlan {
    pub worktree: WorktreeRequest,
    pub home: AgentHomePlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResourcesReceipt {
    pub worktree: WorktreeReceipt,
    pub home: AgentHomeReceipt,
}

/// Generic successful acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acknowledgement {
    pub accepted: bool,
}

impl Default for Acknowledgement {
    fn default() -> Self {
        Self { accepted: true }
    }
}

/// Credential installation acknowledgement correlated with the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialReceipt {
    pub operation_id: String,
    pub installed: bool,
}

/// Agent process-open acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOpenReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub cwd: String,
    pub home: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

/// Correlated proof that an agent home was published.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHomeReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub path: String,
}

/// Correlated proof that an agent process was stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCloseReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
}

/// Read back the exact Open and Close on one observed supervisor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProcessCloseProof {
    pub runtime: crate::AgentRestartRuntime,
    pub close: AgentCloseRequest,
    pub open_request_sha256: String,
    pub worktree_path: String,
}

/// Fence a pending restart on its original runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRestartFence {
    pub predecessor: AgentProcessCloseProof,
    pub successor_operation_id: String,
    pub authority_fence: u64,
    /// With a digest, close the exact journaled successor. Without a digest,
    /// advance the predecessor Close fence only if the successor never arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor_open_request_sha256: Option<String>,
}

/// Correlated proof that a stopped agent's home was removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHomeRemoveReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
}

/// Operation named by a typed runtime failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireOperation {
    BrowserControl,
    Browser,
    UploadAgentAttachment,
    ListAgentFiles,
    ReadAgentFile,
    WriteAgentFile,
    DeleteAgentFile,
    RenameAgentFile,
    CacheSkillArchive,
    RuntimeStatus,
    ToolProxyStatus,
    WorkspaceRemovalSupport,
    ReconcileWorkspaceRemoval,
    Install,
    BootstrapRestore,
    PrepareWorkspace,
    RecoverWorkspacePrepare,
    WorkspaceSetup,
    RemoveWorkspace,
    PrepareAgentResources,
    AddWorktree,
    RemoveWorktree,
    MaterializeAgentHome,
    InstallAgentSkill,
    RemoveAgentHome,
    OpenAgent,
    CloseAgent,
    ProveAgentProcessClosed,
    FenceAgentRestart,
    CloseConfirmedAgentOpen,
    CaptureAgent,
    Checkpoint,
    CheckpointForTeardown,
    ResumeCheckpointWriters,
    Restore,
    Credential,
    Resources,
}

/// A bounded, non-secret runtime refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireFailure {
    pub operation: WireOperation,
    pub code: String,
    pub detail: String,
    pub retryable: bool,
}

/// Opt-in completion receipts keep long archive validation compatible with
/// contract-3 clients that still require the legacy empty HTTP 204 response.
pub const CHECKPOINT_UPLOAD_RECEIPT_MEDIA_TYPE: &str =
    "application/vnd.cma.checkpoint-receipt+json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointUploadResponse {
    Committed {
        object_reference: String,
        sha256: String,
        size_bytes: u64,
    },
    Failure {
        code: String,
        detail: String,
        retryable: bool,
    },
}

/// Requests accepted by a contract-3 runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum RequestFrame {
    BrowserControl(crate::BrowserControlRequest),
    Browser(crate::BrowserRequest),
    UploadAgentAttachment(crate::AgentAttachmentUpload),
    ListAgentFiles(crate::AgentFileListRequest),
    ReadAgentFile(crate::AgentFileReadRequest),
    WriteAgentFile(crate::AgentFileWriteRequest),
    DeleteAgentFile(crate::AgentFileDeleteRequest),
    RenameAgentFile(crate::AgentFileRenameRequest),
    CacheSkillArchive(crate::SkillArchive),
    RuntimeStatus(crate::RuntimeStatusRequest),
    ToolProxyStatus(crate::ToolProxyRequest),
    WorkspaceRemovalSupport(crate::RuntimeStatusRequest),
    ReconcileWorkspaceRemoval(crate::WorkspaceRemovalRequest),
    Install(InstallRequest),
    BootstrapRestore(RestoreBootstrapRequest),
    PrepareWorkspace(WorkspaceRequest),
    RecoverWorkspacePrepare(crate::WorkspacePrepareRecoveryFrame),
    WorkspaceSetup(WorkspaceSetupRequest),
    RemoveWorkspace(WorkspaceRemoveRequest),
    PrepareAgentResources(FencedRequest<AgentResourcesPlan>),
    AddWorktree(FencedRequest<WorktreeRequest>),
    RemoveWorktree(FencedRequest<WorktreeRef>),
    MaterializeAgentHome(FencedRequest<AgentHomePlan>),
    InstallAgentSkill(FencedRequest<crate::AgentSkillInstallRequest>),
    RemoveAgentHome(FencedRequest<AgentHomeRemoveRequest>),
    OpenAgent(FencedRequest<AgentLaunch>),
    CloseAgent(FencedRequest<AgentCloseRequest>),
    CloseConfirmedAgentOpen(FencedRequest<AgentProcessCloseProof>),
    ProveAgentProcessClosed(AgentProcessCloseProof),
    FenceAgentRestart(AgentRestartFence),
    CaptureAgent(AgentRef),
    Checkpoint(CheckpointRequest),
    CheckpointForTeardown(CheckpointHoldRequest),
    ResumeCheckpointWriters(CheckpointWriterResumeRequest),
    Restore(RestoreRequest),
    Credential(CredentialFrame),
    CredentialForReceiver {
        receiver: crate::RuntimeStatusRequest,
        boot_id: String,
        credential: CredentialFrame,
    },
    Resources,
}

impl RequestFrame {
    pub fn has_unexpected_restart_runtime(&self) -> bool {
        match self {
            Self::PrepareAgentResources(request) => request.restart_runtime.is_some(),
            Self::AddWorktree(request) => request.restart_runtime.is_some(),
            Self::RemoveWorktree(request) => request.restart_runtime.is_some(),
            Self::MaterializeAgentHome(request) => request.restart_runtime.is_some(),
            Self::InstallAgentSkill(request) => request.restart_runtime.is_some(),
            Self::RemoveAgentHome(request) => request.restart_runtime.is_some(),
            Self::CloseAgent(request) => request.restart_runtime.is_some(),
            Self::OpenAgent(request) => {
                request.restart_runtime.is_some()
                    && crate::AgentProcessAction::Open
                        .incarnation(
                            request.request.agent_id.as_str(),
                            &request.request.operation_id,
                        )
                        .is_none_or(|incarnation| incarnation == 1)
            }
            _ => false,
        }
    }

    pub const fn operation(&self) -> WireOperation {
        match self {
            Self::Browser(_) => WireOperation::Browser,
            Self::BrowserControl(_) => WireOperation::BrowserControl,
            Self::UploadAgentAttachment(_) => WireOperation::UploadAgentAttachment,
            Self::ListAgentFiles(_) => WireOperation::ListAgentFiles,
            Self::ReadAgentFile(_) => WireOperation::ReadAgentFile,
            Self::WriteAgentFile(_) => WireOperation::WriteAgentFile,
            Self::DeleteAgentFile(_) => WireOperation::DeleteAgentFile,
            Self::RenameAgentFile(_) => WireOperation::RenameAgentFile,
            Self::CacheSkillArchive(_) => WireOperation::CacheSkillArchive,
            Self::RuntimeStatus(_) => WireOperation::RuntimeStatus,
            Self::ToolProxyStatus(_) => WireOperation::ToolProxyStatus,
            Self::WorkspaceRemovalSupport(_) => WireOperation::WorkspaceRemovalSupport,
            Self::ReconcileWorkspaceRemoval(_) => WireOperation::ReconcileWorkspaceRemoval,
            Self::Install(_) => WireOperation::Install,
            Self::BootstrapRestore(_) => WireOperation::BootstrapRestore,
            Self::PrepareWorkspace(_) => WireOperation::PrepareWorkspace,
            Self::RecoverWorkspacePrepare(_) => WireOperation::RecoverWorkspacePrepare,
            Self::WorkspaceSetup(_) => WireOperation::WorkspaceSetup,
            Self::RemoveWorkspace(_) => WireOperation::RemoveWorkspace,
            Self::PrepareAgentResources(_) => WireOperation::PrepareAgentResources,
            Self::AddWorktree(_) => WireOperation::AddWorktree,
            Self::RemoveWorktree(_) => WireOperation::RemoveWorktree,
            Self::MaterializeAgentHome(_) => WireOperation::MaterializeAgentHome,
            Self::InstallAgentSkill(_) => WireOperation::InstallAgentSkill,
            Self::RemoveAgentHome(_) => WireOperation::RemoveAgentHome,
            Self::OpenAgent(_) => WireOperation::OpenAgent,
            Self::CloseAgent(_) => WireOperation::CloseAgent,
            Self::CloseConfirmedAgentOpen(_) => WireOperation::CloseConfirmedAgentOpen,
            Self::ProveAgentProcessClosed(_) => WireOperation::ProveAgentProcessClosed,
            Self::FenceAgentRestart(_) => WireOperation::FenceAgentRestart,
            Self::CaptureAgent(_) => WireOperation::CaptureAgent,
            Self::Checkpoint(_) => WireOperation::Checkpoint,
            Self::CheckpointForTeardown(_) => WireOperation::CheckpointForTeardown,
            Self::ResumeCheckpointWriters(_) => WireOperation::ResumeCheckpointWriters,
            Self::Restore(_) => WireOperation::Restore,
            Self::Credential(_) | Self::CredentialForReceiver { .. } => WireOperation::Credential,
            Self::Resources => WireOperation::Resources,
        }
    }
}

/// Typed replies returned by a contract-3 runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ResponseFrame {
    BrowserControl(crate::BrowserControlReceipt),
    Browser(crate::BrowserReceipt),
    UploadAgentAttachment(crate::AgentAttachmentReceipt),
    ListAgentFiles(crate::AgentFileListReceipt),
    ReadAgentFile(crate::AgentFileReadReceipt),
    WriteAgentFile(crate::AgentFileWriteReceipt),
    DeleteAgentFile(crate::AgentFileDeleteReceipt),
    RenameAgentFile(crate::AgentFileRenameReceipt),
    CacheSkillArchive { sha256: String },
    RuntimeStatus(crate::RuntimeStatus),
    ToolProxyStatus(crate::ToolProxyStatus),
    WorkspaceRemovalSupport(crate::WorkspaceRemovalSupport),
    ReconcileWorkspaceRemoval(crate::WorkspaceRemovalObservation),
    Install(InstallReceipt),
    BootstrapRestore(RestoreBootstrapReceipt),
    PrepareWorkspace(WorkspaceReceipt),
    RecoverWorkspacePrepare(crate::WorkspacePrepareRecoveryReceipt),
    WorkspaceSetup(SetupReceipt),
    RemoveWorkspace(WorkspaceRemoveReceipt),
    PrepareAgentResources(FencedReceipt<AgentResourcesReceipt>),
    AddWorktree(FencedReceipt<WorktreeReceipt>),
    RemoveWorktree(FencedReceipt<WorktreeRemoveReceipt>),
    MaterializeAgentHome(FencedReceipt<AgentHomeReceipt>),
    InstallAgentSkill(FencedReceipt<crate::AgentSkillInstallReceipt>),
    RemoveAgentHome(FencedReceipt<AgentHomeRemoveReceipt>),
    OpenAgent(FencedReceipt<AgentOpenReceipt>),
    CloseAgent(FencedReceipt<AgentCloseReceipt>),
    CloseConfirmedAgentOpen(FencedReceipt<AgentCloseReceipt>),
    ProveAgentProcessClosed(AgentProcessCloseProof),
    FenceAgentRestart(AgentRestartFence),
    CaptureAgent(ConversationSnapshot),
    Checkpoint(CheckpointReceipt),
    CheckpointForTeardown(CheckpointHoldReceipt),
    ResumeCheckpointWriters(CheckpointWriterResumeReceipt),
    Restore(Acknowledgement),
    Credential(CredentialReceipt),
    Resources(ResourceReading),
    Failure(WireFailure),
}

impl ResponseFrame {
    pub fn failure(&self) -> Option<&WireFailure> {
        match self {
            Self::Failure(failure) => Some(failure),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;

pub mod v4 {
    //! Contract-4 POST bodies and receipts for the runtime supervisor.
    //!
    //! The supervisor must compare the envelope's authority fence with current
    //! authority before consulting the receipt ledger by the body's derived
    //! `rt_op_id`. An old fence is an HTTP 409 even for a recorded operation.

    use std::{collections::BTreeMap, fmt};

    use serde::{Deserialize, Serialize};

    use super::{FencedReceipt, FencedRequest};
    use crate::{
        AgentSkill, AgentSlot, CommandReceipt, ConversationId, GithubCredentialRoute, HomeFile,
        HomeSymlink, RuntimeCredential, WorkspaceSource,
    };

    pub const BOOTSTRAP_RUNTIME_PATH: &str = "/runtime/bootstrap";
    pub const INITIALIZE_WORKSPACE_PATH: &str = "/runtime/workspaces/initialize";
    pub const REMOVE_WORKSPACE_PATH: &str = "/runtime/workspaces/remove";
    pub const OPEN_AGENT_COMPLETE_PATH: &str = "/runtime/agents/open-complete";
    pub const PURGE_AGENT_SLOT_PATH: &str = "/runtime/agents/{slot}/purge";
    pub const RESTORE_AND_REOPEN_BATCH_PATH: &str = "/runtime/restore-reopen-batch";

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

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RestoreAndReopenBatchPayload {
        pub rt_op_id: String,
        pub credential: CredentialPlan,
        /// Recorded directory paths for the supervisor to validate and remove
        /// before any agent is reopened.
        pub pending_dir_tombstones: Vec<String>,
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

    #[cfg(test)]
    mod tests {
        use serde::de::DeserializeOwned;
        use serde_json::{json, Value};

        use super::*;

        const FENCE: u64 = u64::MAX;
        const OP: &str = "0000000000000000000000000000000000000000000000000000000000000001";

        fn assert_shape<T: DeserializeOwned + Serialize>(value: Value) {
            let decoded: T = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), value);
        }

        fn assert_request<T: DeserializeOwned + Serialize>(request: Value) {
            assert_shape::<T>(json!({"authority_fence": FENCE, "request": request}));

            let mut missing_id = request.clone();
            assert_eq!(
                missing_id.as_object_mut().unwrap().remove("rt_op_id"),
                Some(json!(OP))
            );
            assert!(serde_json::from_value::<T>(
                json!({"authority_fence": FENCE, "request": missing_id})
            )
            .is_err());
            assert!(serde_json::from_value::<T>(json!({"request": request})).is_err());
        }

        fn assert_receipt<T: DeserializeOwned + Serialize>(receipt: Value) {
            assert_shape::<T>(json!({"authority_fence": FENCE, "receipt": receipt}));
        }

        fn credential() -> Value {
            json!({"value": "fixture-only", "custody_generation": 4})
        }

        fn commands() -> Value {
            json!({
                "commands": ["true"], "timeout_s": 10, "total_timeout_s": 20, "output_limit": 256
            })
        }

        fn workspace() -> Value {
            json!({
                "workspace_id": "ws-1", "name": "repo",
                "source": {"type": "clone", "url": "https://example.test/repo", "reference": "main"},
                "clone_depth": 10
            })
        }

        fn published_workspace() -> Value {
            json!({
                "workspace_id": "ws-1", "name": "repo", "path": "/fixture/repo",
                "resolved_commit": "a".repeat(40)
            })
        }

        fn resources() -> Value {
            json!({
                "agent_id": "agent-1", "worktree": {"workspace": "repo", "name": "branch-1"},
                "base": "main",
                "files": [{"path": "AGENTS.md", "bytes": [97]}],
                "symlinks": [],
                "skills": [{
                    "id": "review", "archive_sha256": "b".repeat(64),
                    "source_url": "https://example.test/skill.tgz"
                }]
            })
        }

        fn prepared_resources() -> Value {
            json!({
                "agent_id": "agent-1", "worktree_path": "/fixture/repo/branch-1",
                "branch": "branch-1", "base_commit": "a".repeat(40), "home": "/fixture/agent-1"
            })
        }

        fn launch() -> Value {
            json!({"program": "fixture-bridge", "args": ["serve"], "env": {"FIXTURE": "example"}})
        }

        fn reopen() -> Value {
            json!({
                "agent_id": "agent-1", "conversation_id": "conversation-1",
                "cwd": "/fixture/repo/branch-1", "home": "/fixture/agent-1", "launch": launch()
            })
        }

        #[test]
        fn chapter_three_posts_have_distinct_routes() {
            assert_eq!(
                [
                    BOOTSTRAP_RUNTIME_PATH,
                    INITIALIZE_WORKSPACE_PATH,
                    REMOVE_WORKSPACE_PATH,
                    OPEN_AGENT_COMPLETE_PATH,
                    PURGE_AGENT_SLOT_PATH,
                    RESTORE_AND_REOPEN_BATCH_PATH,
                ],
                [
                    "/runtime/bootstrap",
                    "/runtime/workspaces/initialize",
                    "/runtime/workspaces/remove",
                    "/runtime/agents/open-complete",
                    "/runtime/agents/{slot}/purge",
                    "/runtime/restore-reopen-batch",
                ]
            );
        }

        #[test]
        fn bootstrap_preserves_credential_install_and_default_workspace() {
            let request = json!({
                "rt_op_id": OP, "credential": credential(), "install": commands(),
                "default_workspace": workspace()
            });
            assert_request::<BootstrapRuntimeRequest>(request.clone());
            assert_receipt::<BootstrapRuntimeResponse>(json!({
                "rt_op_id": OP, "default_workspace": published_workspace(), "install_commands": []
            }));

            let request =
                BootstrapRuntimeRequest::new(FENCE, serde_json::from_value(request).unwrap());
            let debug = format!("{request:?}");
            assert!(debug.contains("<redacted>"));
            assert!(!debug.contains("fixture-only"));
            assert!(!debug.contains("\"true\""));
        }

        #[test]
        fn workspace_posts_preserve_setup_publication_and_removal_scope() {
            assert_request::<InitializeWorkspaceRequest>(json!({
                "rt_op_id": OP, "workspace": workspace(), "setup": commands()
            }));
            assert_receipt::<InitializeWorkspaceResponse>(json!({
                "rt_op_id": OP, "workspace": published_workspace(), "setup_commands": []
            }));
            assert_request::<RemoveWorkspaceRequest>(json!({
                "rt_op_id": OP, "workspace_id": "ws-1", "name": "repo", "agent_slots": ["agent-1"]
            }));
            assert_receipt::<RemoveWorkspaceResponse>(
                json!({"rt_op_id": OP, "workspace_id": "ws-1"}),
            );
        }

        #[test]
        fn initialize_checkpoint_pins_all_three_stage_values() {
            for (stage, expected) in [
                (InitializeWorkspaceStage::Cloned, "cloned"),
                (InitializeWorkspaceStage::SetupDone, "setup_done"),
                (InitializeWorkspaceStage::Published, "published"),
            ] {
                assert_eq!(serde_json::to_value(stage).unwrap(), json!(expected));
                assert_shape::<InitializeWorkspaceCheckpoint>(json!({
                    "rt_op_id": OP, "stage": expected, "resolved_commit": "a".repeat(40)
                }));
            }
            assert!(serde_json::from_value::<InitializeWorkspaceStage>(json!("prepared")).is_err());
        }

        #[test]
        fn open_complete_requires_a_conversation_and_purge_names_the_slot() {
            assert_request::<OpenAgentCompleteRequest>(json!({
                "rt_op_id": OP, "resources": resources(), "launch": launch()
            }));
            assert_receipt::<OpenAgentCompleteResponse>(json!({
                "rt_op_id": OP, "resources": prepared_resources(), "conversation_id": "conversation-1"
            }));
            assert!(serde_json::from_value::<OpenAgentCompleteReceipt>(json!({
                "rt_op_id": OP, "resources": prepared_resources()
            }))
            .is_err());
            assert_request::<PurgeAgentSlotRequest>(json!({
                "rt_op_id": OP, "slot": "agent-1", "worktree": {"workspace": "repo", "name": "branch-1"}
            }));
            assert_request::<PurgeAgentSlotRequest>(json!({"rt_op_id": OP, "slot": "agent-1"}));
            assert_receipt::<PurgeAgentSlotResponse>(json!({"rt_op_id": OP, "slot": "agent-1"}));
        }

        #[test]
        fn restore_batch_carries_tombstones_and_independent_tagged_outcomes() {
            let mut broken = reopen();
            broken["agent_id"] = json!("agent-2");
            broken["conversation_id"] = json!("conversation-2");
            assert_request::<RestoreAndReopenBatchRequest>(json!({
                "rt_op_id": OP, "credential": credential(),
                "pending_dir_tombstones": ["/fixture/old-repo", "/fixture/agent-3"],
                "agents": [reopen(), broken]
            }));
            assert_receipt::<RestoreAndReopenBatchResponse>(json!({
                "rt_op_id": OP,
                "agents": [
                    {"type": "reopened", "agent_id": "agent-1", "conversation_id": "conversation-1"},
                    {"type": "agent_fault", "agent_id": "agent-2", "code": "load_failed",
                     "detail": "invalid conversation history"}
                ]
            }));
            for malformed in [
                json!({"agent_id": "agent-1", "conversation_id": "conversation-1"}),
                json!({"type": "reopened", "agent_id": "agent-1", "code": "load_failed"}),
                json!({"type": "agent_fault", "agent_id": "agent-2", "conversation_id": "conversation-1",
                       "code": "load_failed", "detail": "invalid conversation history"}),
            ] {
                assert!(serde_json::from_value::<AgentReopenOutcome>(malformed).is_err());
            }
        }

        #[test]
        fn fast_prepare_and_restart_use_the_same_envelope() {
            assert_request::<PrepareAgentResourcesRequest>(json!({
                "rt_op_id": OP, "credential": credential(), "resources": resources(),
                "conversation_id": "conversation-1", "launch": launch()
            }));
            assert_receipt::<PrepareAgentResourcesResponse>(json!({
                "rt_op_id": OP, "resources": prepared_resources(), "conversation_id": "conversation-1"
            }));
            assert_request::<RestartAgentRequest>(json!({"rt_op_id": OP, "agent": reopen()}));
            assert_receipt::<RestartAgentResponse>(json!({
                "rt_op_id": OP, "reopened": {"agent_id": "agent-1", "conversation_id": "conversation-1"}
            }));
            let mut missing_conversation = reopen();
            missing_conversation
                .as_object_mut()
                .unwrap()
                .remove("conversation_id");
            assert!(serde_json::from_value::<RestartAgentPayload>(json!({
                "rt_op_id": OP, "agent": missing_conversation
            }))
            .is_err());
        }

        #[test]
        fn stale_fence_is_a_typed_conflict() {
            let refusal = json!({"code": "stale_fence", "current_fence": FENCE});
            assert_shape::<MutationRefusal>(refusal.clone());
            assert_eq!(
                serde_json::from_value::<MutationRefusal>(refusal).unwrap(),
                MutationRefusal::StaleFence {
                    current_fence: FENCE
                }
            );
            assert!(
                serde_json::from_value::<MutationRefusal>(json!({"code": "stale_fence"})).is_err()
            );
        }
    }
}
