use crate::AgentSlot;
pub mod v4;
use serde::{Deserialize, Serialize};
pub use v4::{AgentStartupAccessTool, StartupAccessToolRefusal};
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
    PreparedAgentStatus,
    ToolProxyStatus,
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

/// A runtime mutation paired with the caller's monotonic lifecycle authority.
pub type FencedRequest<T> =
    crate::fenced::FencedRequest<T, v4::MutationProvenance, AgentStartupAccessTool>;

/// A mutation receipt acknowledging the authority that executed it.
pub type FencedReceipt<T> = crate::fenced::FencedReceipt<T, crate::RuntimeStatus>;

use crate::runtime_status::ResourceReading;

/// Resource observations and control commands accepted by the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "t", rename_all = "snake_case"))]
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
    PreparedAgentStatus(crate::PreparedAgentStatusRequest),
    ToolProxyStatus(crate::ToolProxyRequest),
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
            Self::PreparedAgentStatus(_) => WireOperation::PreparedAgentStatus,
            Self::ToolProxyStatus(_) => WireOperation::ToolProxyStatus,
            Self::Resources => WireOperation::Resources,
        }
    }
}

/// Typed replies to runtime observations and control commands.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "t", rename_all = "snake_case"))]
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
    PreparedAgentStatus(crate::PreparedAgentStatus),
    ToolProxyStatus(crate::ToolProxyStatus),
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

pub fn agent_target(request: &RequestFrame) -> Option<&str> {
    Some(match request {
        RequestFrame::UploadAgentAttachment(request) => request.request.agent_id.as_str(),
        RequestFrame::Browser(request) => request.agent_id.as_str(),
        RequestFrame::BrowserControl(request) => request.agent_id.as_str(),
        _ => return None,
    })
}

pub fn v4_agent_target(request: &v4::ControlRequest) -> Option<&str> {
    Some(match request {
        v4::ControlRequest::PrepareAgentResources(request) => {
            request.request.resources.agent_id.as_str()
        }
        v4::ControlRequest::RestartAgent(request) => request.request.agent.agent_id.as_str(),
        v4::ControlRequest::StopAgent(request) => request.request.slot.as_str(),
        v4::ControlRequest::InstallSkill(request) => request.request.install.agent_id.as_str(),
        v4::ControlRequest::RotateCredential(_) => return None,
    })
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RequestFrame { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RequestFrame { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ResponseFrame { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ResponseFrame { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
