#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_operation_spec.rs");

use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentApprovalDecision {
    Allow,
    Deny,
    Abort,
}

impl AgentApprovalDecision {
    // Rule — Return the exact lowercase spelling of each approval decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures approval_label(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Abort => "abort",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentOperationKind {
    SendMessage,
    Steer,
    Interrupt,
    AnswerApproval,
    UpdateSettings,
    RefreshContext,
}

impl AgentOperationKind {
    // Rule — Return the existing lowercase wire tag of the operation kind.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_wire_tag(self, result)))]
    pub const fn wire_tag(self) -> &'static str {
        match self {
            Self::SendMessage => "send_message",
            Self::Steer => "steer",
            Self::Interrupt => "interrupt",
            Self::AnswerApproval => "answer_approval",
            Self::UpdateSettings => "update_settings",
            Self::RefreshContext => "refresh_context",
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentApprovalDecision { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentApprovalDecision { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentOperationKind { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentOperationKind { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
