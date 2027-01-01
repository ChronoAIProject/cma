//! Restricted retained-conversation recovery frames.

use crate::{prompt_identity::PromptIdentity, runtime::RuntimeHandle};
use serde::{Deserialize, Serialize};

mod rules;
use crate::{bounded_text::valid, runtime_ledger_maintenance::lower_hex};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_exports_spec.rs");
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CapacityRecoveryError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("restricted native recovery is unsupported")
    )]
    Unsupported,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("restricted native recovery is unavailable")
    )]
    Unavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("restricted recovery identity is invalid or changed")
    )]
    IdentityConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("native state requires input/output reconciliation")
    )]
    StateUnconfirmed,
    #[cfg_attr(not(verus_keep_ghost), error("retained output boundary is incomplete"))]
    OutputUnconfirmed,
}

pub type CapacityRecoveryResult<T> = Result<T, CapacityRecoveryError>;
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ConfirmedAgentState {
    Idle,
    Working {
        prompt_id: String,
    },
    WaitingApproval {
        prompt_id: String,
        approval_id: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetainedOutputBoundary {
    pub stream_id: String,
    pub acknowledged_through: u64,
    pub first_retained: u64,
    pub observed_through: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetainedAgentTarget {
    pub sandbox_id: String,
    pub agent_id: String,
    pub runtime: RuntimeHandle,
    pub boot_id: String,
    pub provision_generation: u64,
    pub home_identity: String,
    pub conversation_id: String,
    /// Independent of the provider allocation generation.
    pub conversation_generation: u64,
    pub original_open_operation: String,
    pub original_open_sha256: String,
    /// Already admitted turn, never input to submit again.
    pub active_turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CapacityRecoveryRequest {
    pub operation_key: String,
    pub target: RetainedAgentTarget,
    pub writer_fence: u64,
    /// Fresh challenge for this attachment; an earlier observation cannot pass.
    pub challenge: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CapacityRecoveryConfirmation {
    pub request: CapacityRecoveryRequest,
    pub native_state: ConfirmedAgentState,
    pub output: RetainedOutputBoundary,
}

/// Native proof metadata returned by a hosted runtime before the existing
/// conversation WebSocket is attached. The working directory is runtime
/// launch metadata; it is never interpreted as input or sent to the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CapacityRecoveryNativeProof {
    pub confirmation: CapacityRecoveryConfirmation,
    pub cwd: String,
}

impl CapacityRecoveryRequest {
    // Rule — Validate all retained coordinates, writer fence, challenge and original-open evidence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_request_admission(self, result)))]
    pub fn validate(&self) -> CapacityRecoveryResult<()> {
        let target = &self.target;
        if !valid(self.operation_key.as_str(), 256, true)
            || !lower_hex(self.challenge.as_str(), 32)
            || self.writer_fence == 0
            || self.writer_fence == u64::MAX
            || !valid(target.sandbox_id.as_str(), 256, true)
            || !valid(target.agent_id.as_str(), 256, true)
            || !valid(target.runtime.0.as_str(), 512, true)
            || !lower_hex(target.boot_id.as_str(), 32)
            || target.provision_generation == 0
            || !crate::valid_home_identity(target.home_identity.as_str())
            || !valid(target.conversation_id.as_str(), 512, true)
            || target.conversation_generation == 0
            || !rules::original_open_agrees(
                target.original_open_operation.as_str().as_bytes(),
                target.agent_id.as_str().as_bytes(),
            )
            || !lower_hex(target.original_open_sha256.as_str(), 64)
            || match target.active_turn {
                Some(turn) => turn == 0 || turn == u64::MAX,
                None => false,
            }
        {
            Err(CapacityRecoveryError::IdentityConflict)
        } else {
            Ok(())
        }
    }
}

impl CapacityRecoveryConfirmation {
    // formal: core — Confirm identity, native state and output in refusal order. | SHA-256 | The library computes the prompt digest from the proved coordinate projection. | agent_capacity_recovery::rules::confirm_with_prompt
    pub fn validate_for(&self, request: &CapacityRecoveryRequest) -> CapacityRecoveryResult<()> {
        rules::confirm_with_prompt(self, request, |conversation, generation, turn| {
            PromptIdentity::new(conversation, generation, turn)
        })
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for CapacityRecoveryError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for CapacityRecoveryError {}
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ConfirmedAgentState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ConfirmedAgentState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RetainedOutputBoundary { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RetainedOutputBoundary { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RetainedAgentTarget { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RetainedAgentTarget { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CapacityRecoveryRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CapacityRecoveryRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CapacityRecoveryConfirmation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CapacityRecoveryConfirmation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CapacityRecoveryNativeProof { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CapacityRecoveryNativeProof { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
