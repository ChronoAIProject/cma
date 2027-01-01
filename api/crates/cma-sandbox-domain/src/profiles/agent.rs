use cma_types::{AgentProfileId, SkillId};
use serde::{Deserialize, Serialize};

use super::common::ProfileError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ThinkingEffort {
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum PermissionLevel {
    Guarded,
    Autonomous,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SkillSource {
    Ornn,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SkillRef {
    pub source: SkillSource,
    pub id: SkillId,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub version: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentProfileContent {
    /// Isolate this agent's filesystem, processes and local network from siblings.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub isolated_agent: bool,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub model: Option<String>,
    pub thinking_effort: ThinkingEffort,
    pub permission_level: PermissionLevel,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub skills: Vec<SkillRef>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub system_prompt: String,
}

impl PartialEq for SkillRef {
    // formal: core — Compare the exact retained skill references through same_skill_reference.
    fn eq(&self, other: &Self) -> bool {
        same_skill_reference(self, other)
    }
}

impl PartialEq for AgentProfileContent {
    // formal: core — Compare the exact retained profiles through same_agent_profile.
    fn eq(&self, other: &Self) -> bool {
        same_agent_profile(self, other)
    }
}

/// Equality includes the original catalogue identifier and optional version.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures skill_reference_equality_rule(left, right, equal)))]
pub fn same_skill_reference(left: &SkillRef, right: &SkillRef) -> bool {
    left.source as u8 == right.source as u8
        && left.id.as_str() == right.id.as_str()
        && match (&left.version, &right.version) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

/// Retained profile equality includes every field and the exact order of skills.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures agent_profile_equality_rule(left, right, equal)))]
pub fn same_agent_profile(left: &AgentProfileContent, right: &AgentProfileContent) -> bool {
    let same_model = match (&left.model, &right.model) {
        (None, None) => true,
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        _ => false,
    };
    if !same_model
        || left.isolated_agent != right.isolated_agent
        || left.thinking_effort as u8 != right.thinking_effort as u8
        || left.permission_level as u8 != right.permission_level as u8
        || left.system_prompt.as_str() != right.system_prompt.as_str()
        || left.skills.len() != right.skills.len()
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.skills.len(),
            left.skills.len() == right.skills.len(),
            agent_profile_settings(left) == agent_profile_settings(right),
            forall|slot: int| 0 <= slot < index ==> #[trigger] skill_identity(&left.skills@[slot]) == skill_identity(&right.skills@[slot]),
        decreases left.skills.len() - index,
    ))]
    while index < left.skills.len() {
        if !same_skill_reference(&left.skills[index], &right.skills[index]) {
            return false;
        }
        index += 1;
    }
    true
}

impl AgentProfileContent {
    // formal: core — Convert the draft fields into bounded content facts and preserve the exact refusal. | rules::agent_content_refusal
    pub fn validate(&self) -> Result<(), ProfileError> {
        use super::rules::{agent_content_refusal, AgentContentRefusal};
        match agent_content_refusal(
            self.model
                .as_ref()
                .is_some_and(|model| model.trim().is_empty()),
            self.skills.len(),
            self.system_prompt.len(),
            self.skills.iter().any(|skill| skill.id.as_str().is_empty()),
        ) {
            Some(AgentContentRefusal::Model) => Err(ProfileError::new("invalid_model", "model")),
            Some(AgentContentRefusal::SkillCount) => {
                Err(ProfileError::new("too_many_skills", "skills"))
            }
            Some(AgentContentRefusal::SystemPrompt) => {
                Err(ProfileError::new("system_prompt_too_long", "system_prompt"))
            }
            Some(AgentContentRefusal::SkillIdentity) => {
                Err(ProfileError::new("invalid_skill", "skills"))
            }
            None => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentProfileRevision {
    pub profile_id: AgentProfileId,
    pub revision: u32,
    pub content: AgentProfileContent,
    pub digest: String,
    pub published_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentProfileSnapshot {
    pub id: AgentProfileId,
    pub revision: u32,
    pub digest: String,
    pub content: AgentProfileContent,
}

impl From<&AgentProfileRevision> for AgentProfileSnapshot {
    // formal: no decision — Copy the identity, the revision, the digest and the content.
    fn from(revision: &AgentProfileRevision) -> Self {
        Self {
            id: revision.profile_id.clone(),
            revision: revision.revision,
            digest: revision.digest.clone(),
            content: revision.content.clone(),
        }
    }
}

impl PartialEq for AgentProfileSnapshot {
    // formal: core — Compare the exact retained profile snapshot. | profiles::agent::same_agent_profile_snapshot
    fn eq(&self, other: &Self) -> bool {
        same_agent_profile_snapshot(self, other)
    }
}

/// Compare the original profile reference, digest and retained Agent configuration.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures agent_profile_snapshot_equality_rule(left, right, equal)))]
pub fn same_agent_profile_snapshot(
    left: &AgentProfileSnapshot,
    right: &AgentProfileSnapshot,
) -> bool {
    left.id.as_str() == right.id.as_str()
        && left.revision == right.revision
        && left.digest.as_str() == right.digest.as_str()
        && same_agent_profile(&left.content, &right.content)
}
