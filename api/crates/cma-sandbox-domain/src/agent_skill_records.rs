use crate::agent_work::{
    AgentWorkState, ResolvedAgentSkill, ResolvedSkillIdWire, ResolvedSkillSourceWire,
};
use crate::profiles::{SkillRef, SkillSource};
use crate::SandboxModelError;
use cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS;
use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_types::SkillId;
use serde::{Deserialize, Serialize};

pub const MAX_SKILLS: usize = 32;
// At most 512 KiB of bounded installation metadata, retained in the hot Agent record.
pub const MAX_ATTEMPTS: usize = 128;

pub use crate::agent_skill_status::AgentSkillInstallStatus;

pub mod material;
pub use material::skill_operation_id;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillAdmissionOrigin {
    pub operation_id: String,
    pub originating_fence: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentSkillAdmissionOrigin", rename = "AgentSkillAdmissionOrigin", deny_unknown_fields)]
struct AgentSkillAdmissionOriginWire {
    operation_id: String,
    originating_fence: u64,
}

impl Serialize for AgentSkillAdmissionOrigin {
    // formal: no decision — Encode the original operation ID and fence fields.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillAdmissionOriginWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkillAdmissionOrigin {
    // formal: no decision — Read the original operation ID and fence fields.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentSkillAdmissionOriginWire::deserialize(deserializer)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillInstallation {
    pub reference: SkillRef,
    pub origin: Option<AgentSkillAdmissionOrigin>,
    /// Safe preparation retries, retained even when lifecycle work changes step.
    pub preparation_retries: u32,
    /// Exact effective installation being replaced; absent on legacy additive work.
    pub previous: Option<ResolvedAgentSkill>,
    pub status: AgentSkillInstallStatus,
    pub material: Option<ResolvedAgentSkill>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentSkillInstallation", rename = "AgentSkillInstallation", deny_unknown_fields)]
struct AgentSkillInstallationWire {
    #[serde(with = "InstalledSkillRefWire")]
    reference: SkillRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<AgentSkillAdmissionOrigin>,
    #[serde(default, skip_serializing_if = "zero_retries")]
    preparation_retries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<ResolvedAgentSkill>,
    #[serde(with = "InstalledSkillStatusWire")]
    status: AgentSkillInstallStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    material: Option<ResolvedAgentSkill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "SkillRef", rename = "SkillRef", deny_unknown_fields)]
struct InstalledSkillRefWire {
    #[serde(with = "ResolvedSkillSourceWire")]
    source: SkillSource,
    #[serde(with = "ResolvedSkillIdWire")]
    id: SkillId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentSkillInstallStatus", rename = "AgentSkillInstallStatus", rename_all = "snake_case")]
enum InstalledSkillStatusWire {
    Pending,
    Installed,
    Failed,
}

impl Serialize for AgentSkillInstallation {
    // formal: no decision — Encode the original installation fields and optional values.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillInstallationWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkillInstallation {
    // formal: no decision — Decode the original installation fields and optional values.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentSkillInstallationWire::deserialize(deserializer)
    }
}

impl AgentSkillInstallation {
    pub fn new(reference: SkillRef) -> Self {
        Self {
            reference,
            origin: None,
            preparation_retries: 0,
            previous: None,
            status: AgentSkillInstallStatus::Pending,
            material: None,
            error: None,
        }
    }
}
fn zero_retries(value: &u32) -> bool {
    *value == 0
}

/// Construct the pending installation from this Agent's retained work.
// formal: core — Pass the actual work history, profile resolution and next fence. | agent_skill_records::material::pending_skill_installation
pub fn admitted_intent(agent: &crate::agent::Agent, reference: SkillRef) -> AgentSkillInstallation {
    let work = &agent.work;
    material::pending_skill_installation(
        &work.live_skills,
        work.resolved_skills.as_deref(),
        reference,
        work.next_fence,
    )
    .expect("installation history fits a one-based index")
}
// formal: open — Prove exact retained and reserved skill ID and version rules.
pub fn valid_reference(reference: &SkillRef) -> bool {
    let id = reference.id.as_str();
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !AgentProvider::reserved_skill_ids().any(|reserved| reserved == id)
        && reference.version.as_ref().is_some_and(|v| {
            !v.is_empty()
                && !v.starts_with('@')
                && v.len() <= 256
                && v.trim() == v
                && !v.chars().any(char::is_control)
        })
}
// formal: open — Prove bounded history and per-attempt origin, material and status validation.
pub fn validate_installations(
    work: &AgentWorkState,
    profile: &[SkillRef],
) -> Result<(), SandboxModelError> {
    let valid = skill_count(work, profile) <= MAX_SKILLS
        && work.live_skills.len() <= MAX_ATTEMPTS
        && work.live_skills.iter().enumerate().all(|(index, item)| {
            let previous = effective_before(work, &item.reference.id, index);
            valid_reference(&item.reference)
                && item.origin.as_ref().is_none_or(|origin| {
                    origin.operation_id == skill_operation_id(index)
                        && (1..=work.next_fence).contains(&origin.originating_fence)
                })
                && item.preparation_retries < MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
                && (item.previous.is_some() || item.preparation_retries == 0)
                && match &item.previous {
                    Some(expected) => {
                        previous == Some(expected)
                            && expected.validate().is_ok()
                            && item.reference.source == expected.source
                            && item.reference.version.as_deref() != Some(expected.version.as_str())
                    }
                    None => {
                        !profile.iter().any(|r| r.id == item.reference.id)
                            && !work.live_skills[..index]
                                .iter()
                                .any(|r| r.reference.id == item.reference.id)
                    }
                }
                && item.material.as_ref().is_none_or(|m| {
                    m.validate().is_ok()
                        && m.id == item.reference.id
                        && m.source == item.reference.source
                        && item.reference.version.as_deref() == Some(m.version.as_str())
                })
                && match item.status {
                    AgentSkillInstallStatus::Pending => {
                        index + 1 == work.live_skills.len() && item.error.is_none()
                    }
                    AgentSkillInstallStatus::Installed => {
                        item.material.is_some() && item.error.is_none()
                    }
                    AgentSkillInstallStatus::Failed => item
                        .error
                        .as_ref()
                        .is_some_and(|e| !e.is_empty() && e.len() <= 256),
                }
        });
    if valid {
        Ok(())
    } else {
        Err(SandboxModelError::invalid_value("agent.work.live_skills"))
    }
}
/// Latest runtime-confirmed material; failed attempts never replace it.
// formal: core — Select material from the whole retained installation list. | agent_skill_records::material::effective_skill_material
pub fn effective<'a>(work: &'a AgentWorkState, id: &SkillId) -> Option<&'a ResolvedAgentSkill> {
    effective_before(work, id, work.live_skills.len())
}
// formal: core — Forward the original retained installation prefix and resolved profile. | agent_skill_records::material::effective_skill_material
fn effective_before<'a>(
    work: &'a AgentWorkState,
    id: &SkillId,
    end: usize,
) -> Option<&'a ResolvedAgentSkill> {
    material::effective_skill_material(&work.live_skills[..end], work.resolved_skills.as_deref(), id)
}
// formal: open — Prove exact distinct union cardinality across profile and retained attempts.
pub fn skill_count(work: &AgentWorkState, profile: &[SkillRef]) -> usize {
    profile
        .iter()
        .map(|r| &r.id)
        .chain(work.live_skills.iter().map(|r| &r.reference.id))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// Check retained Agent work before admitting a live skill.
pub fn idle(agent: &crate::agent::Agent) -> bool {
    agent.status == crate::status::AgentStatus::Ready
        && agent.work.is_settled()
        && agent.requested_stop_reason.is_none()
        && agent.conversation.active_turn.is_none()
        && agent
            .conversation
            .queued_messages
            .iter()
            .all(|m| m.state == crate::queued_message::QueuedMessageState::Delivered)
        && agent
            .conversation
            .first_message
            .as_ref()
            .is_none_or(|m| m.is_terminal())
        && agent
            .conversation
            .operation
            .as_ref()
            .is_none_or(|o| !o.blocks_dispatch())
}
