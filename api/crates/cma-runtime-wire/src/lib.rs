//! Shared runtime supervisor wire contracts.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub use agent_client_protocol_schema::v1::SessionId as ConversationId;

pub mod agent_sandbox {
    pub mod model;
    pub mod pool {
        pub mod claim;
        pub mod home_origin;
    }
}
pub mod desktop_ownership {
    pub mod diagnostics;
    mod values;
    pub mod wire;

    pub use values::{DesktopOwnership, DesktopOwnershipChallenge};
}
pub mod hosted {
    pub mod acp_inbound;
    pub mod permission_state;
}
pub mod agent;
pub mod agent_attachment;
pub mod agent_capacity_recovery;
pub mod agent_filesystem;
pub mod agent_process_identity;
pub mod agent_skill_install;
mod bounded_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bounded_text_exports_spec.rs");
pub mod browser;
pub mod browser_control;
pub mod byte_sink;
mod canonical_uuid;
pub mod capabilities;
pub mod checkpoint;
pub mod conversation;
pub mod fenced;
pub mod github_repository_scope;
pub mod home_request_equality;
pub mod home_snapshot;
pub mod home_snapshot_equality;
pub mod home_snapshot_export;
pub mod home_volume;
pub mod owner_protocol;
pub mod prepared_agent_status;
pub mod prompt_identity;
pub mod provider_finality;
pub mod resource_execution_protocol;
pub mod runtime;
pub mod runtime_bootstrap;
pub mod runtime_control_relay;
pub mod runtime_failure;
pub mod runtime_ledger_collection;
pub mod runtime_ledger_collection_artifact;
pub mod runtime_ledger_maintenance;
pub mod runtime_ledger_retirement;
pub mod runtime_ledger_status;
pub mod runtime_output;
pub mod runtime_startup_policy;
pub mod runtime_status;
pub mod runtime_versions;
pub mod stale_turn;
mod stale_turn_evidence_rules;
mod stale_turn_match_rules;
pub mod tool_proxy;
pub mod wire;
pub mod workspace;

pub use agent::{AgentSkill, AgentSlot, HomeFile, HomeSymlink};
pub use agent_skill_install::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
pub use bounded_text::{has_non_whitespace, valid_owner_text};
pub use canonical_uuid::canonical_uuid;
pub use conversation::PermissionLocator;
pub use github_repository_scope::GithubRepositoryScope;
pub use runtime::{
    CommandReceipt, GithubCredentialRoute, RuntimeCredential, DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    DEFAULT_COMMAND_TIMEOUT_SECONDS, DEFAULT_TOTAL_TIMEOUT_SECONDS,
};
pub use runtime_output::RuntimeOutputSource;
pub use runtime_status::valid_home_identity;
pub use workspace::WorkspaceSource;

use agent::SkillArchive;
use agent_attachment::{AgentAttachmentReceipt, AgentAttachmentUpload};
use agent_filesystem::{
    AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileListReceipt, AgentFileListRequest,
    AgentFileReadReceipt, AgentFileReadRequest, AgentFileRenameReceipt, AgentFileRenameRequest,
    AgentFileWriteReceipt, AgentFileWriteRequest,
};
use browser::{BrowserReceipt, BrowserRequest};
use browser_control::{BrowserControlReceipt, BrowserControlRequest};
use prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
use runtime_failure::WireValueError as AdapterError;
use runtime_status::{RuntimeStatus, RuntimeStatusRequest};
use tool_proxy::{ToolProxyRequest, ToolProxyStatus};

type Result<T> = std::result::Result<T, AdapterError>;

use provider_finality::provider_request_digest;
