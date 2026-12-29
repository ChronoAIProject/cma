//! Shared runtime control wire types.
//!
//! Layer 4 consumes these shapes. This crate defines and serializes them,
//! while the supervisor owns filesystem and process behavior.

use serde::{Deserialize, Serialize};

use crate::ResourceReading;
pub use cma_runtime_wire::wire::{
    AgentRef, WireFailure, WireOperation, AGENT_COMPUTER_STATUS_MEDIA_TYPE,
    AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE, AGENT_RESOURCES_STATUS_MEDIA_TYPE,
    AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE, GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
    GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
};

#[path = "v4/agent_startup_access_tool.rs"]
mod agent_startup_access_tool;
pub use agent_startup_access_tool::AgentStartupAccessTool;

/// A runtime mutation paired with the caller's monotonic lifecycle authority.
pub type FencedRequest<T> =
    cma_runtime_wire::fenced::FencedRequest<T, v4::MutationProvenance, AgentStartupAccessTool>;

/// A receipt acknowledging the authority that executed the mutation.
pub type FencedReceipt<T> = cma_runtime_wire::fenced::FencedReceipt<T, crate::RuntimeStatus>;

/// Resource observations and control commands accepted by the runtime.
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

#[cfg(test)]
#[path = "../wire_tests.rs"]
mod tests;

pub mod v4;
