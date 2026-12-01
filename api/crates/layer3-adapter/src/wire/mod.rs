//! Shared runtime control wire types.
//!
//! Layer 4 consumes these shapes. This crate defines and serializes them,
//! while the supervisor owns filesystem and process behavior.

use serde::{Deserialize, Serialize};

use crate::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentLaunch, AgentSlot,
    ConversationSnapshot, CredentialFrame, InstallReceipt, InstallRequest, ResourceReading,
    SetupReceipt, WorkspaceReceipt, WorkspaceRemoveReceipt, WorkspaceRemoveRequest,
    WorkspaceRequest, WorkspaceSetupRequest, WorktreeReceipt, WorktreeRef, WorktreeRemoveReceipt,
    WorktreeRequest,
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
    pub provenance: Option<v4::MutationProvenance>,
}

impl<T> FencedRequest<T> {
    pub fn new(authority_fence: u64, request: T) -> Self {
        Self {
            authority_fence,
            request,
            provenance: None,
        }
    }

    pub fn new_v4(authority_fence: u64, request: T, provenance: v4::MutationProvenance) -> Self {
        Self {
            authority_fence,
            request,
            provenance: Some(provenance),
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
    PrepareWorkspace,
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
    CaptureAgent,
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
    PrepareWorkspace(WorkspaceRequest),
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
    CaptureAgent(AgentRef),
    Credential(CredentialFrame),
    CredentialForReceiver {
        receiver: crate::RuntimeStatusRequest,
        boot_id: String,
        credential: CredentialFrame,
    },
    Resources,
}

impl RequestFrame {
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
            Self::PrepareWorkspace(_) => WireOperation::PrepareWorkspace,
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
            Self::CaptureAgent(_) => WireOperation::CaptureAgent,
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
    PrepareWorkspace(WorkspaceReceipt),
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
    CaptureAgent(ConversationSnapshot),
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
#[path = "../wire_tests.rs"]
mod tests;

pub mod v4;
