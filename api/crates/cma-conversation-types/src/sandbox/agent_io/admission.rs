use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::sandbox::AgentOperationKind;
use cma_types::AgentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSourceKind {
    UserInterface,
    Api,
    Trigger,
    Onboarding,
    Channel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCommandSource {
    pub kind: AgentSourceKind,
    pub reference: String,
}

/// 幂等范围由授权身份决定，策略修订本身不产生新范围。
/// 身份是否跨凭据轮换保持不变由授权适配器决定；独立 API bearer 绑定具体 custody。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAuthorizationRevision {
    pub authority_id: String,
    pub policy_revision: u64,
    pub grant_revision: Option<u64>,
    /// Optional stable replay namespace chosen by the authorization adapter.
    /// Replaces `authority_id` only for idempotency; execution still uses `authority_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_principal: Option<String>,
}

impl AgentAuthorizationRevision {
    pub fn idempotency_scope(&self, agent_id: &AgentId, kind: AgentOperationKind) -> String {
        // Length-delimited serialization avoids delimiter and prefix collisions.
        self.scope_digest(
            &(&self.authority_id, agent_id, kind),
            &(
                "replay-principal-v1",
                &self.replay_principal,
                agent_id,
                kind,
            ),
        )
    }

    pub fn valid_replay_principal(&self) -> bool {
        self.replay_principal.as_ref().is_none_or(|principal| {
            !principal.is_empty()
                && principal.len() <= 256
                && !principal
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
        })
    }

    pub fn scope_digest(&self, legacy: &impl Serialize, principal: &impl Serialize) -> String {
        // Serializing Some(p) emits p itself. Keep the legacy tuple untouched
        // when no stable namespace was recorded by the authorization adapter.
        let bytes = if self.replay_principal.is_some() {
            serde_json::to_vec(principal)
        } else {
            serde_json::to_vec(legacy)
        }
        .expect("typed idempotency scope is serializable");
        format!("{:x}", Sha256::digest(bytes))
    }
}

pub const STARTUP_COMMAND_AUTHORITY_PREFIX: &str = "agent-startup:";
/// Authority of a command admitted under an owner's Guild launch grant. The
/// grant id follows the prefix.
pub const GUILD_LAUNCH_AUTHORITY_PREFIX: &str = "guild-launch:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentResponseStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

impl AgentResponseStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}
