//! Admission of a content-pinned Skill install or upgrade.

use crate::decisions::safe_component;
use crate::enforcement::{exact_bytes, lower_hex};
use cma_runtime_wire::agent_skill_install::skill_operation_id;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_install_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SkillVersion<'a> {
    pub id: &'a str,
    pub version: Option<&'a [u8]>,
    pub archive: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreviousSkillReceipt<'a> {
    pub agent: &'a [u8],
    pub skill: &'a [u8],
    pub archive: &'a [u8],
    pub digest: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SkillUpgradeEvidence<'a> {
    pub sequence: u64,
    pub previous: SkillVersion<'a>,
    pub previous_receipt: Option<PreviousSkillReceipt<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SkillInstallEvidence<'a> {
    pub operation: &'a str,
    pub digest: &'a [u8],
    pub computed_digest: &'a [u8],
    pub agent: &'a str,
    pub current: SkillVersion<'a>,
    pub upgrade: Option<SkillUpgradeEvidence<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillInstallRefusal {
    AgentName,
    SkillName,
    ImmutableRequest,
    PreviousInstallation,
}

/// Rule — An explicit version must have one to 256 bytes. Omission is accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures skill_version_rule(version, allowed)))]
pub fn skill_version_allowed(version: Option<&[u8]>) -> bool {
    match version {
        None => true,
        Some(value) => !value.is_empty() && value.len() <= 256,
    }
}

/// Rule — Refuse the first invalid name, immutable request or previous installation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_install_refusal_rule(evidence, result)))]
pub fn skill_install_refusal(evidence: SkillInstallEvidence<'_>) -> Option<SkillInstallRefusal> {
    let agent_bytes = evidence.agent.as_bytes();
    let skill_bytes = evidence.current.id.as_bytes();
    if !safe_component(agent_bytes) {
        return Some(SkillInstallRefusal::AgentName);
    }
    if !safe_component(skill_bytes) {
        return Some(SkillInstallRefusal::SkillName);
    }

    let sequence = match evidence.upgrade {
        Some(upgrade) => Some(upgrade.sequence),
        None => None,
    };
    let expected = skill_operation_id(evidence.agent, evidence.current.id, sequence);
    if evidence.current.id == "nyxid"
        || evidence.current.id == "ornn-agent-manual-cli"
        || !exact_bytes(evidence.digest, evidence.computed_digest)
        || evidence.operation != expected.as_str()
        || !skill_version_allowed(evidence.current.version)
        || !lower_hex(evidence.current.archive, 64)
    {
        return Some(SkillInstallRefusal::ImmutableRequest);
    }

    if let Some(upgrade) = evidence.upgrade {
        let previous = upgrade.previous;
        let same_version = match (previous.version, evidence.current.version) {
            (None, None) => true,
            (Some(before), Some(after)) => exact_bytes(before, after),
            _ => false,
        };
        if upgrade.sequence == 0
            || previous.id != evidence.current.id
            || same_version
            || !skill_version_allowed(previous.version)
            || !lower_hex(previous.archive, 64)
        {
            return Some(SkillInstallRefusal::PreviousInstallation);
        }
        if let Some(receipt) = upgrade.previous_receipt {
            if !exact_bytes(receipt.agent, agent_bytes)
                || !exact_bytes(receipt.skill, skill_bytes)
                || !exact_bytes(receipt.archive, previous.archive)
                || receipt.digest.len() != 64
            {
                return Some(SkillInstallRefusal::PreviousInstallation);
            }
        }
    }
    None
}
