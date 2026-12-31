//! Durable skill installation history; profile material remains immutable.
use super::{Agent, AgentLogKind, AgentStatus, AgentWorkState, ResolvedAgentSkill, SandboxModelError};
use crate::profiles::{AgentProvider, SkillRef};
use cma_sandbox_domain::agent_input_idle::{agent_input_idle, AgentInputActivity};
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub const MAX_SKILLS: usize = 32;
// At most 512 KiB of bounded installation metadata, retained in the hot Agent record.
#[doc(hidden)]
pub const MAX_ATTEMPTS: usize = 128;

pub use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;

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
fn skill_operation_id(index: usize) -> String {
    format!("install-skill:{}", index + 1)
}
fn preparation_retry(old: &AgentSkillInstallation, new: &AgentSkillInstallation) -> bool {
    if old.previous.is_none()
        || old.material.is_some()
        || new.preparation_retries >= layer3_adapter::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
    {
        return false;
    }
    let mut expected = old.clone();
    expected.preparation_retries = old.preparation_retries.saturating_add(1);
    expected == *new
}
#[doc(hidden)]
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
pub(super) fn validate_installations(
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
                && item.preparation_retries
                    < layer3_adapter::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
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
pub fn effective<'a>(
    work: &'a AgentWorkState,
    id: &crate::SkillId,
) -> Option<&'a ResolvedAgentSkill> {
    effective_before(work, id, work.live_skills.len())
}
fn effective_before<'a>(
    work: &'a AgentWorkState,
    id: &crate::SkillId,
    end: usize,
) -> Option<&'a ResolvedAgentSkill> {
    work.live_skills[..end]
        .iter()
        .rev()
        .find(|item| item.reference.id == *id && item.status == AgentSkillInstallStatus::Installed)
        .and_then(|item| item.material.as_ref())
        .or_else(|| work.resolved_skills.as_ref()?.iter().find(|m| m.id == *id))
}
#[doc(hidden)]
pub fn skill_count(work: &AgentWorkState, profile: &[SkillRef]) -> usize {
    profile
        .iter()
        .map(|r| &r.id)
        .chain(work.live_skills.iter().map(|r| &r.reference.id))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}
/// Capacity for a new identifier and for replacing an installed identifier.
/// Activity, ownership and observed runtime support are checked separately.
pub fn capacity(agent: &Agent) -> (bool, bool) {
    if agent.work.live_skills.len() >= MAX_ATTEMPTS {
        return (false, false);
    }
    let installed = agent
        .work
        .live_skills
        .iter()
        .filter(|item| item.status == AgentSkillInstallStatus::Installed)
        .filter_map(|item| item.material.as_ref())
        .chain(agent.work.resolved_skills.iter().flatten());
    let upgrade = installed.into_iter().any(|material| {
        valid_reference(&SkillRef {
            source: material.source,
            id: material.id.clone(),
            version: Some(material.version.clone()),
        })
    });
    (
        skill_count(&agent.work, &agent.profile.content.skills) < MAX_SKILLS,
        upgrade,
    )
}

#[doc(hidden)]
pub fn admitted_intent(agent: &Agent, reference: SkillRef) -> AgentSkillInstallation {
    let previous = effective(&agent.work, &reference.id).cloned();
    AgentSkillInstallation {
        previous,
        origin: Some(AgentSkillAdmissionOrigin {
            operation_id: skill_operation_id(agent.work.live_skills.len()),
            originating_fence: agent.work.next_fence,
        }),
        ..AgentSkillInstallation::new(reference)
    }
}

// formal: core — Check the retained activity including the current operation. | cma_sandbox_domain::agent_input_idle::agent_input_idle
pub fn idle(agent: &Agent) -> bool {
    idle_for_input(
        agent,
        agent.conversation.operation.as_ref().map(|operation| operation.state),
    )
}

#[doc(hidden)]
// formal: core — Check the same retained activity while the caller validates its own operation separately. | cma_sandbox_domain::agent_input_idle::agent_input_idle
pub fn idle_except_current_operation(agent: &Agent) -> bool {
    idle_for_input(agent, None)
}

// formal: core — Project the current Agent and queue into the shared idle-state rule. | cma_sandbox_domain::agent_input_idle::agent_input_idle
fn idle_for_input(agent: &Agent, operation: Option<AgentOperationDelivery>) -> bool {
    agent_input_idle(
        AgentInputActivity {
            status: agent.status,
            work_settled: agent.work.is_settled(),
            stop_requested: agent.requested_stop_reason.is_some(),
            active_turn: agent.conversation.active_turn,
            first_message: agent
                .conversation
                .first_message
                .as_ref()
                .map(|message| message.state),
            operation,
        },
        &agent.conversation.queued_messages,
    )
}

/// Exact exception used by both durable conversation stores. Everything in work
/// other than scheduling this one request must retain its previous value.
pub fn is_install_admission(current: &Agent, next: &Agent) -> bool {
    let Some(item) = next.work.live_skills.last() else {
        return false;
    };
    if !idle(current)
        || !valid_reference(&item.reference)
        || *item != admitted_intent(current, item.reference.clone())
        || next.work.live_skills.len() != current.work.live_skills.len() + 1
        || !next.work.live_skills.starts_with(&current.work.live_skills)
        || validate_installations(&next.work, &next.profile.content.skills).is_err()
    {
        return false;
    }
    let mut expected = current.work.clone();
    expected.live_skills.push(item.clone());
    expected.settle(next.updated_at.clone());
    let mut conversation = next.conversation.clone();
    conversation.last_seq = current.conversation.last_seq;
    expected == next.work && current.status == next.status && conversation == current.conversation
}

/// The worker may only pin material, retry the same intent, or publish its result.
/// It cannot edit conversation, profile, other skills, or lifecycle receipts.
pub fn validate_install_work(
    current: &Agent,
    worktree: &super::Worktree,
    mutation: &super::store::AgentWorkMutation,
) -> Result<(), super::store::SandboxStoreError> {
    use super::store::SandboxStoreError as Error;
    let next = &mutation.agent;
    if current.status != AgentStatus::Ready
        || current.conversation.active_turn.is_some()
        || current.requested_stop_reason.is_some()
        || worktree.status != super::WorktreeStatus::Ready
        || mutation.worktree.is_some()
        || mutation.sandbox_event.is_some()
    {
        return Err(Error::Conflict);
    }
    let old = current.work.live_skills.last().ok_or(Error::Conflict)?;
    let new = next.work.live_skills.last().ok_or(Error::Conflict)?;
    if old.status != AgentSkillInstallStatus::Pending
        || old.reference != new.reference
        || old.previous != new.previous
        || old.origin != new.origin
        || current.work.live_skills.len() != next.work.live_skills.len()
        || current.work.live_skills[..current.work.live_skills.len() - 1]
            != next.work.live_skills[..next.work.live_skills.len() - 1]
    {
        return Err(Error::Conflict);
    }
    let mut expected = current.clone();
    match new.status {
        AgentSkillInstallStatus::Pending if old.material.is_none() && new.material.is_some() => {
            if new.error.is_some() || !mutation.agent_logs.is_empty() {
                return Err(Error::Conflict);
            }
            expected
                .work
                .live_skills
                .last_mut()
                .expect("present")
                .material = new.material.clone();
        }
        AgentSkillInstallStatus::Pending if old == new || preparation_retry(old, new) => {
            if (!mutation.agent_logs.is_empty()
                && !super::store::agent_cleanup_capacity_retry(current, mutation))
                || next.work.ready_at <= mutation.appended_at
            {
                return Err(Error::Conflict);
            }
            expected
                .work
                .live_skills
                .last_mut()
                .expect("present")
                .preparation_retries = new.preparation_retries;
            expected
                .work
                .retry(&mutation.holder, mutation.fence, next.work.ready_at.clone())
                .map_err(|_| Error::Conflict)?;
        }
        AgentSkillInstallStatus::Installed | AgentSkillInstallStatus::Failed => {
            if old.material != new.material
                || old.preparation_retries != new.preparation_retries
                || (new.status == AgentSkillInstallStatus::Installed && old.material.is_none())
                || mutation.agent_logs
                    != vec![AgentLogKind::SkillInstallationChanged {
                        skill_id: new.reference.id.as_str().into(),
                        status: new.status,
                    }]
            {
                return Err(Error::Conflict);
            }
            *expected.work.live_skills.last_mut().expect("present") = new.clone();
            expected.work.settle(mutation.appended_at.clone());
        }
        _ => return Err(Error::Conflict),
    }
    expected.updated_at = mutation.appended_at.clone();
    expected.revision = next.revision;
    expected.conversation.last_seq = next.conversation.last_seq;
    if expected == *next {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}
