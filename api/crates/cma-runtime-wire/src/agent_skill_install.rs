//! Content-pinned skill installation and replacement in an existing Agent home.
use crate::{AgentSkill, AgentSlot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
mod install_fields;

pub use install_fields::skill_operation_id;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_skill_install_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillInstallRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub skill: AgentSkill,
    pub upgrade: Option<Box<AgentSkillUpgrade>>,
}

#[derive(Deserialize)]
#[serde(rename = "AgentSkillInstallRequest", deny_unknown_fields)]
struct AgentSkillInstallRequestEncoding {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub skill: AgentSkill,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<Box<AgentSkillUpgrade>>,
}

#[derive(Serialize)]
#[serde(rename = "AgentSkillInstallRequest", deny_unknown_fields)]
struct AgentSkillInstallRequestEncodingRef<'a> {
    pub operation_id: &'a String,
    pub request_sha256: &'a String,
    pub agent_id: &'a AgentSlot,
    pub skill: &'a AgentSkill,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: &'a Option<Box<AgentSkillUpgrade>>,
}

impl Serialize for AgentSkillInstallRequest {
    // formal: blocked — Emit the retained skill-install fields in wire order. | serde | The generated serializer owns field names and optional-field encoding. | skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillInstallRequestEncodingRef {
            operation_id: &self.operation_id,
            request_sha256: &self.request_sha256,
            agent_id: &self.agent_id,
            skill: &self.skill,
            upgrade: &self.upgrade,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkillInstallRequest {
    // formal: blocked — Decode the exact retained skill payload schema. | Serde boundary | Serde owns field selection, optional defaults and typed JSON refusals. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = AgentSkillInstallRequestEncoding::deserialize(deserializer)?;
        Ok(Self {
            operation_id: value.operation_id,
            request_sha256: value.request_sha256,
            agent_id: value.agent_id,
            skill: value.skill,
            upgrade: value.upgrade,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillUpgrade {
    pub sequence: u64,
    pub previous: AgentSkill,
    /// Absent only for a skill materialized with the immutable Agent home.
    pub previous_receipt: Option<AgentSkillInstallReceipt>,
}

#[derive(Deserialize)]
#[serde(rename = "AgentSkillUpgrade", deny_unknown_fields)]
struct AgentSkillUpgradeEncoding {
    pub sequence: u64,
    pub previous: AgentSkill,
    /// Absent only for a skill materialized with the immutable Agent home.
    pub previous_receipt: Option<AgentSkillInstallReceipt>,
}

#[derive(Serialize)]
#[serde(rename = "AgentSkillUpgrade", deny_unknown_fields)]
struct AgentSkillUpgradeEncodingRef<'a> {
    pub sequence: &'a u64,
    pub previous: &'a AgentSkill,
    /// Absent only for a skill materialized with the immutable Agent home.
    pub previous_receipt: &'a Option<AgentSkillInstallReceipt>,
}

impl Serialize for AgentSkillUpgrade {
    // formal: blocked — Emit the retained skill-install fields in wire order. | serde | The generated serializer owns field names and optional-field encoding. | skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillUpgradeEncodingRef {
            sequence: &self.sequence,
            previous: &self.previous,
            previous_receipt: &self.previous_receipt,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkillUpgrade {
    // formal: blocked — Decode the exact retained skill payload schema. | Serde boundary | Serde owns field selection, optional defaults and typed JSON refusals. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = AgentSkillUpgradeEncoding::deserialize(deserializer)?;
        Ok(Self {
            sequence: value.sequence,
            previous: value.previous,
            previous_receipt: value.previous_receipt,
        })
    }
}

impl AgentSkillInstallRequest {
    // formal: core — Preserve the supplied slot and skill, construct the install identity and attach its computed digest. | sha2 and serde_json boundary | The checked request constructor binds the fields before serialization and hashing. | agent_skill_install::install_fields::assemble_install
    pub fn new(agent_id: AgentSlot, skill: AgentSkill) -> Self {
        let mut value = install_fields::assemble_install(agent_id, skill, None);
        value.request_sha256 = value.computed_sha256();
        value
    }
    // formal: core — Preserve the supplied upgrade evidence, construct the upgrade identity and attach its computed digest. | sha2 and serde_json boundary | The checked request constructor binds the fields before serialization and hashing. | agent_skill_install::install_fields::assemble_upgrade
    pub fn upgrade(
        agent_id: AgentSlot,
        skill: AgentSkill,
        previous: AgentSkill,
        previous_receipt: Option<AgentSkillInstallReceipt>,
        sequence: u64,
    ) -> Self {
        let mut value =
            install_fields::assemble_upgrade(agent_id, skill, previous, previous_receipt, sequence);
        value.request_sha256 = value.computed_sha256();
        value
    }
    // Rule — Return zero for an initial installation and the recorded sequence for each upgrade.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == skill_request_sequence_rule(self)))]
    pub fn sequence(&self) -> u64 {
        let sequence = match &self.upgrade {
            Some(upgrade) => Some(upgrade.sequence),
            None => None,
        };
        sequence_selection::select_skill_install_sequence(sequence)
    }
    // Rule — Select the exact initial-install or upgrade operation ID from the supplied record.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_request_operation_rule(self, result@)))]
    pub fn expected_operation_id(&self) -> String {
        let sequence = match &self.upgrade {
            Some(upgrade) => Some(upgrade.sequence),
            None => None,
        };
        install_fields::skill_operation_id(
            self.agent_id.0.as_str(),
            self.skill.id.as_str(),
            sequence,
        )
    }
    // formal: blocked — Hash the framed skill material and optional previous install evidence. | sha2 and serde_json | The libraries own JSON byte encoding and SHA-256. The projections, framing and lowercase renderer have checked contracts. | skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
    pub fn computed_sha256(&self) -> String {
        let content = serde_json::to_vec(&install_fields::skill_material(self))
            .expect("serializable skill material");
        let previous = self.upgrade.as_ref().map(|upgrade| {
            serde_json::to_vec(&install_fields::upgrade_material(upgrade))
                .expect("serializable previous installation")
        });
        let mut digest = Sha256::new();
        install_fields::encode_install_material(&mut digest, &content, previous.as_deref());
        crate::byte_sink::digest_hex(&digest.finalize().into())
    }
    // formal: core — Compare the stored digest to the digest of the current covered fields. | sha2 and serde_json boundary | Pass the unmodified stored text and computed value to the exact comparison. | byte_sink::digest_matches
    pub fn has_valid_sha256(&self) -> bool {
        crate::byte_sink::digest_matches(&self.request_sha256, &self.computed_sha256())
    }
}

mod sequence_selection {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;

    // Rule — Preserve each explicit sequence, including zero, or return zero if no upgrade is present.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::skill_install_sequence_selection_rule(sequence, result)))]
    pub fn select_skill_install_sequence(sequence: Option<u64>) -> u64 {
        match sequence {
            Some(value) => value,
            None => 0,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillInstallReceipt {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub skill_id: String,
    pub archive_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename = "AgentSkillInstallReceipt", deny_unknown_fields)]
struct AgentSkillInstallReceiptEncoding {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub skill_id: String,
    pub archive_sha256: String,
}

#[derive(Serialize)]
#[serde(rename = "AgentSkillInstallReceipt", deny_unknown_fields)]
struct AgentSkillInstallReceiptEncodingRef<'a> {
    pub operation_id: &'a String,
    pub request_sha256: &'a String,
    pub agent_id: &'a AgentSlot,
    pub skill_id: &'a String,
    pub archive_sha256: &'a String,
}

impl Serialize for AgentSkillInstallReceipt {
    // formal: blocked — Emit the retained skill-install fields in wire order. | serde | The generated serializer owns field names and optional-field encoding. | skill_install_selection::skill_install_retains_identity_and_validates_exact_receipt_fields
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillInstallReceiptEncodingRef {
            operation_id: &self.operation_id,
            request_sha256: &self.request_sha256,
            agent_id: &self.agent_id,
            skill_id: &self.skill_id,
            archive_sha256: &self.archive_sha256,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkillInstallReceipt {
    // formal: blocked — Decode the exact retained skill payload schema. | Serde boundary | Serde owns field selection, optional defaults and typed JSON refusals. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = AgentSkillInstallReceiptEncoding::deserialize(deserializer)?;
        Ok(Self {
            operation_id: value.operation_id,
            request_sha256: value.request_sha256,
            agent_id: value.agent_id,
            skill_id: value.skill_id,
            archive_sha256: value.archive_sha256,
        })
    }
}
impl AgentSkillInstallReceipt {
    // Rule — Copy the request operation, digest, Agent slot and skill identity into the receipt.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_receipt_copy_rule(&result, request)))]
    pub fn from_request(request: &AgentSkillInstallRequest) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            agent_id: AgentSlot(request.agent_id.0.clone()),
            skill_id: request.skill.id.clone(),
            archive_sha256: request.skill.archive_sha256.clone(),
        }
    }
    // Rule — Match all five retained identity fields against their stored request counterparts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == skill_receipt_match_rule(self, request)))]
    pub fn matches(&self, request: &AgentSkillInstallRequest) -> bool {
        self.operation_id.as_str() == request.operation_id.as_str()
            && self.request_sha256.as_str() == request.request_sha256.as_str()
            && self.agent_id.0.as_str() == request.agent_id.0.as_str()
            && self.skill_id.as_str() == request.skill.id.as_str()
            && self.archive_sha256.as_str() == request.skill.archive_sha256.as_str()
    }
}

#[cfg(test)]
#[path = "agent_skill_install_tests.rs"]
mod tests;

/// Each preparation budget is durable and belongs to one immutable upgrade request.
pub const MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS: u32 = 5;

/// Terminal, owner-actionable replacement failures; no runtime loss is implied.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentSkillUpgradeRefusal {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Save edits outside the skill directory and restore the installed archive's files before retrying.")
    )]
    Modified,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Restore access to the exact previous archive or its checksum-verified warm cache before retrying.")
    )]
    PreviousUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Ask an infrastructure operator to archive settled retained skill trees; CMA has no retention cleanup endpoint. Preserve pending evidence, then retry.")
    )]
    RetentionFull,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("The previous version remains effective. Preserve the staged trees; save and restore local skill edits, then retry with a new key.")
    )]
    RecoveryConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("The previous version remains effective. Preparation failed five times; restore the archive or runtime dependency, then retry with a new key.")
    )]
    PreparationExhausted,
}
impl AgentSkillUpgradeRefusal {
    // Rule — Return the stable wire code for each terminal skill upgrade refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_install_refusal_code_rule(self, result)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Modified => "agent_skill_upgrade_modified",
            Self::PreviousUnavailable => "agent_skill_upgrade_previous_unavailable",
            Self::RetentionFull => "agent_skill_upgrade_retention_full",
            Self::RecoveryConflict => "agent_skill_upgrade_recovery_conflict",
            Self::PreparationExhausted => "agent_skill_upgrade_preparation_exhausted",
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for AgentSkillUpgradeRefusal { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for AgentSkillUpgradeRefusal {}
