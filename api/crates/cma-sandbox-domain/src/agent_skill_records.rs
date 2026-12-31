use crate::agent_work::{AgentWorkState, ResolvedAgentSkill};
use crate::profiles::SkillRef;
use crate::SandboxModelError;
use cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS;
use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_types::SkillId;
use serde::{Deserialize, Serialize};

pub const MAX_SKILLS: usize = 32;
// At most 512 KiB of bounded installation metadata, retained in the hot Agent record.
pub const MAX_ATTEMPTS: usize = 128;

pub use crate::agent_skill_status::AgentSkillInstallStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSkillAdmissionOrigin {
    pub operation_id: String,
    pub originating_fence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSkillInstallation {
    pub reference: SkillRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<AgentSkillAdmissionOrigin>,
    /// Safe preparation retries, retained even when lifecycle work changes step.
    #[serde(default, skip_serializing_if = "zero_retries")]
    pub preparation_retries: u32,
    /// Exact effective installation being replaced; absent on legacy additive work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<ResolvedAgentSkill>,
    pub status: AgentSkillInstallStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<ResolvedAgentSkill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
// formal: open — Prove the exact one-based installation operation ID.
pub fn skill_operation_id(index: usize) -> String {
    format!("install-skill:{}", index + 1)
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
// formal: open — Prove this wrapper selects the last installed material or retained profile fallback.
pub fn effective<'a>(work: &'a AgentWorkState, id: &SkillId) -> Option<&'a ResolvedAgentSkill> {
    effective_before(work, id, work.live_skills.len())
}
// formal: open — Prove the latest installed material and profile fallback within the prefix.
fn effective_before<'a>(
    work: &'a AgentWorkState,
    id: &SkillId,
    end: usize,
) -> Option<&'a ResolvedAgentSkill> {
    work.live_skills[..end]
        .iter()
        .rev()
        .find(|item| item.reference.id == *id && item.status == AgentSkillInstallStatus::Installed)
        .and_then(|item| item.material.as_ref())
        .or_else(|| work.resolved_skills.as_ref()?.iter().find(|m| m.id == *id))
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
