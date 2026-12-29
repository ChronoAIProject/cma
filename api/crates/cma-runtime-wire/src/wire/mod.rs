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
///
/// The fence is transport authority, not part of the immutable request digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FencedRequest<T> {
    pub authority_fence: u64,
    pub request: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<v4::MutationProvenance>,
    /// Transport-only consent tool material for numbered Agent Open and Restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_access_tool: Option<AgentStartupAccessTool>,
}

impl<T> FencedRequest<T> {
    // formal: no decision — Store the fence and payload with absent transport metadata.
    pub fn new(authority_fence: u64, request: T) -> Self {
        Self {
            authority_fence,
            request,
            provenance: None,
            startup_access_tool: None,
        }
    }

    // formal: no decision — Store the fence, payload and provenance with no startup tool.
    pub fn new_v4(authority_fence: u64, request: T, provenance: v4::MutationProvenance) -> Self {
        Self {
            authority_fence,
            request,
            provenance: Some(provenance),
            startup_access_tool: None,
        }
    }
}
