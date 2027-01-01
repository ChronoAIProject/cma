use crate::agent_work::{
    AgentWorkState, ResolvedAgentSkill, ResolvedSkillIdWire, ResolvedSkillSourceWire,
};
use crate::profiles::{SkillRef, SkillSource};
use crate::SandboxModelError;
use cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS;
use cma_types::SkillId;
use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SKILLS: usize = 32;
// At most 512 KiB of bounded installation metadata, retained in the hot Agent record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ATTEMPTS: usize = 128;

pub use crate::agent_skill_status::AgentSkillInstallStatus;

pub mod capacity;
pub mod history;
pub mod material;
pub mod reference;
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
    // formal: no decision — Build a pending installation without history.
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
// formal: core — Pass the stored number of retries. | agent::lifecycle::counter_unset
fn zero_retries(value: &u32) -> bool {
    crate::agent::lifecycle::counter_unset(&u64::from(*value))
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
// formal: core — Pass the retained catalogue identifier and version verbatim. | agent_skill_records::reference::valid_live_skill_reference
pub fn valid_reference(reference: &SkillRef) -> bool {
    reference::valid_live_skill_reference(reference.id.as_str(), reference.version.as_deref())
}
// formal: core — Pass the original history, profile, resolution and next fence, and keep the recorded field error. | agent_skill_records::history::valid_skill_history
pub fn validate_installations(
    work: &AgentWorkState,
    profile: &[SkillRef],
) -> Result<(), SandboxModelError> {
    if history::valid_skill_history(
        profile,
        &work.live_skills,
        work.resolved_skills.as_deref(),
        work.next_fence,
        MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS,
    ) {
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
// formal: core — Count the original profile and retained attempt catalogue IDs. | agent_skill_records::capacity::catalogue_skill_count
pub fn skill_count(work: &AgentWorkState, profile: &[SkillRef]) -> usize {
    capacity::catalogue_skill_count(profile, &work.live_skills)
}

/// Check retained Agent work before admitting a live skill.
// formal: core — Pass the status, the settled work and every open part of the conversation. | agent::lifecycle::agent_is_idle
pub fn idle(agent: &crate::agent::Agent) -> bool {
    let conversation = &agent.conversation;
    crate::agent::lifecycle::agent_is_idle(
        agent.status,
        agent.work.is_settled(),
        agent.requested_stop_reason.as_ref(),
        conversation.active_turn,
        &conversation.queued_messages,
        conversation.first_message.as_ref().map(|message| message.state),
        conversation.operation.as_ref().map(|operation| operation.state),
    )
}
