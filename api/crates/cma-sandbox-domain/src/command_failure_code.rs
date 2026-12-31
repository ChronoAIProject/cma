//! Retained command refusals and their public and budget projections.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::budget_error::BudgetError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_failure_code_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandFailureCode {
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
}

impl CommandFailureCode {
    /// Preserve the predecessor reader contract for new failures and default
    /// public projections. Missing prerequisites prevent execution; they do not
    /// establish revoked authority, a missing Agent, or a transient outage.
    /// Keep the precise variants for diagnostics and reading retained records.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_budget_error_rule(self, result)))]
    pub fn budget_error(self) -> Option<BudgetError> {
        match self {
            Self::OwnerBudgetExhausted => Some(BudgetError::OwnerExhausted),
            Self::TurnBudgetExhausted => Some(BudgetError::TurnExhausted),
            Self::BudgetUnavailable => Some(BudgetError::Unavailable),
            Self::PlatformBudgetExhausted => Some(BudgetError::PlatformExhausted),
            _ => None,
        }
    }

    // formal: core — Map the actual budget refusal to its command failure code. | command_failure_code::command_failure_from_budget
    pub fn from_budget(reason: BudgetError) -> Self {
        command_failure_from_budget(reason)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_legacy_code_rule(self, result)))]
    pub fn legacy_code(self) -> Self {
        match self {
            Self::CredentialSetupRequired
            | Self::ConnectionsRequired
            | Self::OwnerBudgetExhausted
            | Self::TurnBudgetExhausted
            | Self::BudgetUnavailable
            | Self::PlatformBudgetExhausted
            | Self::SessionCapacityUnavailable => Self::ExecutionFailed,
            code => code,
        }
    }
}

/// Map the original budget refusal to the retained command failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_from_budget_rule(reason, result)))]
pub fn command_failure_from_budget(reason: BudgetError) -> CommandFailureCode {
    match reason {
        BudgetError::OwnerExhausted => CommandFailureCode::OwnerBudgetExhausted,
        BudgetError::TurnExhausted => CommandFailureCode::TurnBudgetExhausted,
        BudgetError::Unavailable | BudgetError::InvalidPolicy => {
            CommandFailureCode::BudgetUnavailable
        }
        BudgetError::PlatformExhausted => CommandFailureCode::PlatformBudgetExhausted,
    }
}

#[derive(Deserialize)]
#[serde(rename = "CommandFailureCode", rename_all = "snake_case")]
enum StoredCommandFailureCode {
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
}

impl Serialize for CommandFailureCode {
    // formal: core — Write the exact stored variant name and ordinal. | command_failure_code::command_failure_wire_form
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (ordinal, name) = command_failure_wire_form(*self);
        serializer.serialize_unit_variant("CommandFailureCode", ordinal, name)
    }
}

impl<'de> Deserialize<'de> for CommandFailureCode {
    // formal: core — Decode the ordinal observed by the existing Serde reader. | command_failure_code::command_failure_from_ordinal
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ordinal = stored_command_failure_ordinal(deserializer)?;
        command_failure_from_ordinal(ordinal)
            .ok_or_else(|| serde::de::Error::custom("unknown command failure ordinal"))
    }
}

// formal: blocked — Decode the original command failure representation. | Serde | The derived enum reader determines accepted representations and their exact errors. | command_failure_code::stored_command_failure_forms_match_the_legacy_codec
fn stored_command_failure_ordinal<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    StoredCommandFailureCode::deserialize(deserializer).map(|stored| stored as u32)
}

/// Each refusal keeps the name and ordinal of its original wire variant.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures command_failure_wire_rule(code, form)))]
pub fn command_failure_wire_form(code: CommandFailureCode) -> (u32, &'static str) {
    match code {
        CommandFailureCode::QueueTimeout => (0, "queue_timeout"),
        CommandFailureCode::SandboxReviveTimeout => (1, "sandbox_revive_timeout"),
        CommandFailureCode::AuthorityRevoked => (2, "authority_revoked"),
        CommandFailureCode::AuthorityUnavailable => (3, "authority_unavailable"),
        CommandFailureCode::CredentialSetupRequired => (4, "credential_setup_required"),
        CommandFailureCode::ConnectionsRequired => (5, "connections_required"),
        CommandFailureCode::AgentUnavailable => (6, "agent_unavailable"),
        CommandFailureCode::TargetTurnChanged => (7, "target_turn_changed"),
        CommandFailureCode::RuntimeUnavailable => (8, "runtime_unavailable"),
        CommandFailureCode::RuntimeLost => (9, "runtime_lost"),
        CommandFailureCode::ExecutionFailed => (10, "execution_failed"),
        CommandFailureCode::OwnerBudgetExhausted => (11, "owner_budget_exhausted"),
        CommandFailureCode::TurnBudgetExhausted => (12, "turn_budget_exhausted"),
        CommandFailureCode::BudgetUnavailable => (13, "budget_unavailable"),
        CommandFailureCode::PlatformBudgetExhausted => (14, "platform_budget_exhausted"),
        CommandFailureCode::SessionCapacityUnavailable => (15, "session_capacity_unavailable"),
    }
}

/// Decode only the ordinals originally assigned to a command refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures stored_command_failure_rule(ordinal, code)))]
pub fn command_failure_from_ordinal(ordinal: u32) -> Option<CommandFailureCode> {
    match ordinal {
        0 => Some(CommandFailureCode::QueueTimeout),
        1 => Some(CommandFailureCode::SandboxReviveTimeout),
        2 => Some(CommandFailureCode::AuthorityRevoked),
        3 => Some(CommandFailureCode::AuthorityUnavailable),
        4 => Some(CommandFailureCode::CredentialSetupRequired),
        5 => Some(CommandFailureCode::ConnectionsRequired),
        6 => Some(CommandFailureCode::AgentUnavailable),
        7 => Some(CommandFailureCode::TargetTurnChanged),
        8 => Some(CommandFailureCode::RuntimeUnavailable),
        9 => Some(CommandFailureCode::RuntimeLost),
        10 => Some(CommandFailureCode::ExecutionFailed),
        11 => Some(CommandFailureCode::OwnerBudgetExhausted),
        12 => Some(CommandFailureCode::TurnBudgetExhausted),
        13 => Some(CommandFailureCode::BudgetUnavailable),
        14 => Some(CommandFailureCode::PlatformBudgetExhausted),
        15 => Some(CommandFailureCode::SessionCapacityUnavailable),
        _ => None,
    }
}
