//! Content-pinned skill installation and replacement in an existing Agent home.
use crate::{AgentSkill, AgentSlot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    // formal: no decision — Pass the retained fields through the generated serializer.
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
    // formal: no decision — Pass the retained fields through the generated serializer.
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
    // formal: blocked — Construct the message with its specified inputs and derived operation identity. | wire construction | Exact delegation and digest or operation identity construction are unproved.
    pub fn new(agent_id: AgentSlot, skill: AgentSkill) -> Self {
        let operation_id = format!("agent:{}:skill:{}:install:v1", agent_id.as_str(), skill.id);
        let mut value = Self {
            operation_id,
            request_sha256: String::new(),
            agent_id,
            skill,
            upgrade: None,
        };
        value.request_sha256 = value.computed_sha256();
        value
    }
    // formal: blocked — Construct the message with its specified inputs and derived operation identity. | wire construction | Exact delegation and digest or operation identity construction are unproved.
    pub fn upgrade(
        agent_id: AgentSlot,
        skill: AgentSkill,
        previous: AgentSkill,
        previous_receipt: Option<AgentSkillInstallReceipt>,
        sequence: u64,
    ) -> Self {
        let mut value = Self::new(agent_id, skill);
        value.upgrade = Some(Box::new(AgentSkillUpgrade {
            sequence,
            previous,
            previous_receipt,
        }));
        value.operation_id = value.expected_operation_id();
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
    // formal: blocked — Select the exact initial-install or upgrade operation ID, including the explicit upgrade sequence. | wire encoding | The formatting and branch composition are unproved.
    pub fn expected_operation_id(&self) -> String {
        match &self.upgrade {
            Some(upgrade) => format!(
                "agent:{}:skill:{}:upgrade:{}:v1",
                self.agent_id.as_str(),
                self.skill.id,
                upgrade.sequence
            ),
            None => format!(
                "agent:{}:skill:{}:install:v1",
                self.agent_id.as_str(),
                self.skill.id
            ),
        }
    }
    // formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
    pub fn computed_sha256(&self) -> String {
        // The replaceable archive URL carries no content identity or credentials.
        let content = serde_json::to_vec(&(
            &self.agent_id,
            &self.skill.id,
            &self.skill.name,
            &self.skill.version,
            &self.skill.archive_sha256,
        ))
        .expect("serializable skill material");
        let mut digest = Sha256::new();
        digest.update(b"chrono.agent.skill.install.v1\0");
        digest.update(content);
        if let Some(upgrade) = &self.upgrade {
            digest.update(b"\0upgrade:v1\0");
            digest.update(
                serde_json::to_vec(&(
                    upgrade.sequence,
                    &upgrade.previous.id,
                    &upgrade.previous.name,
                    &upgrade.previous.version,
                    &upgrade.previous.archive_sha256,
                    &upgrade.previous_receipt,
                ))
                .expect("serializable previous installation"),
            );
        }
        format!("{:x}", digest.finalize())
    }
    // formal: blocked — Accept the request exactly when the stored digest equals the digest of its covered fields. | wire equality | The field framing, library digest integration and result equality are unproved.
    pub fn has_valid_sha256(&self) -> bool {
        self.request_sha256 == self.computed_sha256()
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
    // formal: no decision — Pass the retained fields through the generated serializer.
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
    // formal: no decision — Copy the exact request operation, digest, Agent and skill identity into the receipt.
    pub fn from_request(request: &AgentSkillInstallRequest) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            agent_id: request.agent_id.clone(),
            skill_id: request.skill.id.clone(),
            archive_sha256: request.skill.archive_sha256.clone(),
        }
    }
    // formal: blocked — Require the current request and all retained receipt identity fields to agree. | wire equality | The complete receipt comparison and computed request digest wiring are unproved.
    pub fn matches(&self, request: &AgentSkillInstallRequest) -> bool {
        *self == Self::from_request(request)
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
