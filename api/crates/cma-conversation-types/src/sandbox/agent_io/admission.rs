#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::command_authority::{
    guild_authority_suffix, startup_authority_present, startup_operation_suffix,
};
use crate::sandbox::AgentOperationKind;
use cma_types::AgentId;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentSourceKind {
    UserInterface,
    Api,
    Trigger,
    Onboarding,
    Channel,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentCommandSource {
    pub kind: AgentSourceKind,
    pub reference: String,
}

/// 幂等范围由授权身份决定，策略修订本身不产生新范围。
/// 身份是否跨凭据轮换保持不变由授权适配器决定；独立 API bearer 绑定具体 custody。
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentAuthorizationRevision {
    pub authority_id: String,
    pub policy_revision: u64,
    pub grant_revision: Option<u64>,
    /// Optional stable replay namespace chosen by the authorization adapter.
    /// Replaces `authority_id` only for idempotency; execution still uses `authority_id`.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub replay_principal: Option<String>,
}

impl AgentAuthorizationRevision {
    // formal: core — Report whether the retained authority names the Guild launch namespace. | UTF-8 byte projection | Apply the Guild namespace rule to the entire retained authority and report presence of its offset. | sandbox::agent_io::command_authority::guild_authority_suffix
    pub fn has_guild_launch_authority(&self) -> bool {
        guild_authority_suffix(self.authority_id.as_bytes()).is_some()
    }

    // formal: core — Borrow the retained Guild launch grant suffix. | str::get UTF-8 slice | Read from the proved offset through the end of the same authority string. | sandbox::agent_io::command_authority::guild_authority_suffix
    pub fn guild_launch_grant(&self) -> Option<&str> {
        let start = guild_authority_suffix(self.authority_id.as_bytes())?;
        self.authority_id.get(start..)
    }

    // formal: core — Report whether the retained authority names the Agent startup namespace. | UTF-8 byte projection | Apply the startup namespace rule to the entire retained authority. | sandbox::agent_io::command_authority::startup_authority_present
    pub fn has_startup_command_authority(&self) -> bool {
        startup_authority_present(self.authority_id.as_bytes())
    }

    // formal: core — Borrow the retained Agent startup operation suffix. | str::get UTF-8 slice | Read from the proved offset through the end of the same authority string. | sandbox::agent_io::command_authority::startup_operation_suffix
    pub fn startup_command_operation(&self) -> Option<&str> {
        let start = startup_operation_suffix(self.authority_id.as_bytes())?;
        self.authority_id.get(start..)
    }

    // formal: core — Scope the operation to the agent and operation kind using the current authority or a stable replay principal. | sandbox::agent_io::admission::operation_scope_inputs
    pub fn idempotency_scope(&self, agent_id: &AgentId, kind: AgentOperationKind) -> String {
        // AgentId is Serde-transparent over this original string.
        let (legacy, replay) = operation_scope_inputs(
            &self.authority_id,
            &self.replay_principal,
            &agent_id.0,
            kind.wire_tag(),
        );
        self.scope_digest(&legacy, &replay)
    }

    // formal: core — Serialize and hash the principal input when a replay principal exists, or the legacy input otherwise. | sandbox::agent_io::admission::scope_input
    pub fn scope_digest(&self, legacy: &impl Serialize, principal: &impl Serialize) -> String {
        // Serializing Some(p) emits p itself. Keep the legacy tuple untouched
        // when no stable namespace was recorded by the authorization adapter.
        let bytes = match scope_input(&self.replay_principal, legacy, principal) {
            ScopeInput::Legacy(input) => serde_json::to_vec(input),
            ScopeInput::Principal(input) => serde_json::to_vec(input),
        }
        .expect("typed idempotency scope is serializable");
        format!("{:x}", Sha256::digest(bytes))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl AgentAuthorizationRevision {
    #[expect(
        clippy::manual_map,
        reason = "Verus checks the borrowed principal in each branch"
    )]
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures replay_revision_result(self, r)))]
    pub fn valid_replay_principal(&self) -> bool {
        let principal = match self.replay_principal.as_ref() {
            Some(text) => Some(text.as_str()),
            None => None,
        };
        replay_principal_allowed(principal)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScopeInput<'a, Legacy, Principal> {
    Legacy(&'a Legacy),
    Principal(&'a Principal),
}

// Rule — Select the supplied principal input exactly when the replay principal is present.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selected_scope(replay_principal, legacy, principal, r)))]
pub fn scope_input<'a, Legacy, Principal>(
    replay_principal: &Option<String>,
    legacy: &'a Legacy,
    principal: &'a Principal,
) -> ScopeInput<'a, Legacy, Principal> {
    if replay_principal.is_some() {
        ScopeInput::Principal(principal)
    } else {
        ScopeInput::Legacy(legacy)
    }
}

// Rule — Accept principal text lengths from 1 through 256 UTF-8 bytes inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures replay_principal_length(bytes, r)))]
pub fn replay_principal_bytes_allowed(bytes: usize) -> bool {
    bytes != 0 && bytes <= 256
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentResponseStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

impl AgentResponseStatus {
    // Rule — A response is terminal exactly when it is completed, failed, or cancelled.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures terminal_status(self, r)))]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

type LegacyOperationScope<'a, Agent, Kind> = (&'a String, &'a Agent, Kind);
type ReplayOperationScope<'a, Agent, Kind> = (&'static str, &'a Option<String>, &'a Agent, Kind);

// Rule — The legacy tuple includes authority, agent, and kind. The replay tuple adds the namespace label and uses the recorded principal in place of authority.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures operation_scope_fields(authority, principal, agent, kind, r)))]
pub fn operation_scope_inputs<'a, Agent, Kind: Copy>(
    authority: &'a String,
    principal: &'a Option<String>,
    agent: &'a Agent,
    kind: Kind,
) -> (
    LegacyOperationScope<'a, Agent, Kind>,
    ReplayOperationScope<'a, Agent, Kind>,
) {
    (
        (authority, agent, kind),
        ("replay-principal-v1", principal, agent, kind),
    )
}

// Rule — Accept an absent principal or a nonempty principal of up to 256 UTF-8 bytes with no control or whitespace scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures replay_principal_text(principal, r)))]
pub fn replay_principal_allowed(principal: Option<&str>) -> bool {
    let Some(value) = principal else {
        return true;
    };
    let bytes = value.as_bytes();
    if !replay_principal_bytes_allowed(bytes.len()) {
        return false;
    }

    let mut scalars = value.chars();
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(
            invariant
                replay_text_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
                principal == Some(value),
                0 < value.spec_bytes().len() <= 256,
            decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
        )
    )]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        // Unicode Cc has the two permanently fixed ranges used by char::is_control.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') || scalar.is_whitespace() {
            return false;
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentSourceKind { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentSourceKind { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentCommandSource { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentCommandSource { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentAuthorizationRevision { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentAuthorizationRevision { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentResponseStatus { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentResponseStatus { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
