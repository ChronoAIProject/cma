use serde::{Deserialize, Serialize};

use crate::profiles::{SkillRef, SkillSource};
use cma_types::SkillId;

use super::SandboxModelError;

mod fence;
mod settlement;
pub use settlement::{ordinary_agent_settled, pending_skill_due, pending_skill_record};
pub use fence::{last_allocated_work_fence, ordinary_work_owner_matches};
pub use fence::{
    hydrated_operation_fence, ordinary_work_assignment, ordinary_work_retry,
    retained_operation_fence, work_control_fence,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_work/resolved_skill_spec.rs");
#[cfg(verus_keep_ghost)]
include!("agent_work/effect_spec.rs");

/// Immutable skill selection admitted with the first home-materialization intent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
pub struct ResolvedAgentSkill {
    pub source: SkillSource,
    pub id: SkillId,
    pub name: Option<String>,
    pub version: String,
    pub archive_sha256: String,
}

// Keep the codec separate so enclosing stored work state can still derive Serde.
#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ResolvedAgentSkill",
    rename = "ResolvedAgentSkill",
    deny_unknown_fields
)]
struct ResolvedAgentSkillWire {
    #[serde(with = "ResolvedSkillSourceWire")]
    source: SkillSource,
    #[serde(with = "ResolvedSkillIdWire")]
    id: SkillId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    version: String,
    archive_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SkillSource",
    rename = "SkillSource",
    rename_all = "snake_case"
)]
pub(crate) enum ResolvedSkillSourceWire {
    Ornn,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "SkillId", transparent)]
pub(crate) struct ResolvedSkillIdWire(String);

impl Serialize for ResolvedAgentSkill {
    // formal: no decision — Preserve the existing Serde fields and optional name.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ResolvedAgentSkillWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ResolvedAgentSkill {
    // formal: no decision — Read the original Serde fields and optional name.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ResolvedAgentSkillWire::deserialize(deserializer)
    }
}

impl PartialEq for ResolvedAgentSkill {
    // formal: core — Compare the exact retained skill. | agent_work::same_resolved_agent_skill
    fn eq(&self, other: &Self) -> bool {
        same_resolved_agent_skill(self, other)
    }
}

/// Preserve the full retained selection and installed archive identity.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures resolved_agent_skill_equality_rule(left, right, equal)))]
pub fn same_resolved_agent_skill(left: &ResolvedAgentSkill, right: &ResolvedAgentSkill) -> bool {
    left.source as u8 == right.source as u8
        && left.id.as_str() == right.id.as_str()
        && left.version.as_str() == right.version.as_str()
        && left.archive_sha256.as_str() == right.archive_sha256.as_str()
        && match (&left.name, &right.name) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

impl ResolvedAgentSkill {
    // formal: open — Prove the exact retained skill text and digest requirements.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self.id.as_str().is_empty()
            || self.id.as_str().len() > 256
            || self.name.as_ref().is_some_and(|name| {
                name.is_empty()
                    || name.len() > 256
                    || name.trim() != name
                    || name.chars().any(char::is_control)
            })
            || self.version.is_empty()
            || self.version.len() > 256
            || self.version.trim() != self.version
            || self.version.chars().any(char::is_control)
            || self.archive_sha256.len() != 64
            || !self
                .archive_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(SandboxModelError::invalid_value(
                "agent.work.resolved_skills",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

/// Immutable physical effects retained as receipts or unresolved cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentEffect {
    AddWorktree,
    MaterializeHome,
    OpenConversation,
    CloseProcess,
    RemoveHome,
    RemoveWorktree,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentEffect", rename = "AgentEffect", rename_all = "snake_case")]
enum AgentEffectWire {
    AddWorktree,
    MaterializeHome,
    OpenConversation,
    #[serde(alias = "ensure_process_closed")]
    CloseProcess,
    RemoveHome,
    RemoveWorktree,
}

impl Serialize for AgentEffect {
    // formal: no decision — Write the original retained effect tag.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentEffectWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentEffect {
    // formal: no decision — Read the original effect tags and historical alias.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentEffectWire::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkReceipt {
    #[serde(rename = "step")]
    pub effect: AgentEffect,
    pub operation_id: String,
    pub request_sha256: String,
    pub completed_at: String,
}

impl AgentWorkReceipt {
    // formal: core — Match the exact retained effect tag. | agent_work::agent_process_effect
    pub fn is_process_effect(&self) -> bool {
        agent_process_effect(self.effect)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCleanupDebt {
    #[serde(rename = "step")]
    pub effect: AgentEffect,
    pub operation_id: String,
    pub request_sha256: String,
}

impl AgentCleanupDebt {
    /// Track the exact unresolved Open effect until its result or cleanup is proven.
    pub fn open(operation_id: String, request_sha256: String) -> Self {
        Self {
            effect: AgentEffect::OpenConversation,
            operation_id,
            request_sha256,
        }
    }

    pub fn worktree(operation_id: String, request_sha256: String) -> Self {
        Self {
            effect: AgentEffect::AddWorktree,
            operation_id,
            request_sha256,
        }
    }

    pub fn materialize_home(operation_id: String, request_sha256: String) -> Self {
        Self {
            effect: AgentEffect::MaterializeHome,
            operation_id,
            request_sha256,
        }
    }

    // formal: core — Match the exact retained effect tag. | agent_work::agent_open_effect
    pub fn is_open(&self) -> bool {
        agent_open_effect(self.effect)
    }

    // formal: core — Match the exact retained effect tag. | agent_work::agent_retirement_local_effect
    pub fn is_retirement_local(&self) -> bool {
        agent_retirement_local_effect(self.effect)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_process_effect_rule(effect, result)))]
pub fn agent_process_effect(effect: AgentEffect) -> bool {
    matches!(effect, AgentEffect::OpenConversation | AgentEffect::CloseProcess)
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_open_effect_rule(effect, result)))]
pub fn agent_open_effect(effect: AgentEffect) -> bool {
    matches!(effect, AgentEffect::OpenConversation)
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_retirement_local_effect_rule(effect, result)))]
pub fn agent_retirement_local_effect(effect: AgentEffect) -> bool {
    matches!(
        effect,
        AgentEffect::AddWorktree | AgentEffect::MaterializeHome | AgentEffect::OpenConversation
    )
}

pub use crate::original_open_receipt::OriginalOpenReceipt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkState {
    /// Immutable admission evidence; abandoned worktree data is retained until parent retirement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktree_recoveries: Vec<crate::worktree_recovery_records::AgentWorktreeRecovery>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_skills: Vec<crate::agent_skill_records::AgentSkillInstallation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_conversation_id: Option<String>,
    #[serde(skip)]
    op_lease: Option<crate::lease::ActiveOpLease>,
    #[serde(skip)]
    operation_fence: u64,
    pub ready_at: String,
    pub next_fence: u64,
    /// Commands through this order were admitted before the latest owner restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_restart_command_order: Option<u64>,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<AgentWorkLease>,
    #[serde(default)]
    pub receipts: Vec<AgentWorkReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_open: Option<OriginalOpenReceipt>,
    #[serde(default)]
    pub cleanup_debt: Vec<AgentCleanupDebt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_not_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_skills: Option<Vec<ResolvedAgentSkill>>,
}

impl AgentWorkState {
    // formal: no decision — Borrow the operation lease retained by this work state.
    pub fn operation_lease(&self) -> Option<&crate::lease::ActiveOpLease> {
        self.op_lease.as_ref()
    }

    // formal: no decision — Return the recorded operation fence.
    pub fn operation_fence(&self) -> u64 {
        self.operation_fence
    }

    // formal: core — Install the original lease and its checked monotone fence. | agent_work::fence::retained_operation_fence
    pub fn hydrate_operation_lease(&mut self, lease: Option<crate::lease::ActiveOpLease>) {
        let (fence, lease) = retained_operation_fence(self.operation_fence, lease);
        self.operation_fence = fence;
        self.op_lease = lease;
    }

    // formal: core — Pass the retained private fence and new observation to the checked maximum. | agent_work::fence::hydrated_operation_fence
    pub fn hydrate_operation_fence(&mut self, fence: u64) {
        self.operation_fence = hydrated_operation_fence(self.operation_fence, fence);
    }

    pub fn settled(ready_at: String) -> Self {
        Self {
            worktree_recoveries: Vec::new(),
            live_skills: Vec::new(),
            warm_conversation_id: None,
            op_lease: None,
            operation_fence: 0,
            ready_at,
            next_fence: 1,
            pre_restart_command_order: None,
            attempts: 0,
            lease: None,
            receipts: Vec::new(),
            original_open: None,
            cleanup_debt: Vec::new(),
            cleanup_not_before: None,
            resolved_skills: None,
        }
    }

    // formal: core — Take the last retained row and select it only in the pending state. | agent_work::settlement::pending_skill_record
    pub fn pending_skill(&self) -> Option<&crate::agent_skill_records::AgentSkillInstallation> {
        pending_skill_record(self.live_skills.last().map(|skill| (skill, skill.status)))
    }

    // formal: core — Pass the actual operation, cleanup, timestamp and retained pending skill. | agent_work::settlement::ordinary_agent_settled
    pub fn is_settled(&self) -> bool {
        ordinary_agent_settled(
            self.op_lease.as_ref(),
            &self.cleanup_debt,
            self.cleanup_not_before.as_deref(),
            self.pending_skill(),
        )
    }

    // formal: core — Check the same exact cleanup and pending skill fields while ignoring numbered custody. | agent_work::settlement::ordinary_agent_settled
    pub fn is_settled_except_operation_lease(&self) -> bool {
        ordinary_agent_settled::<crate::lease::ActiveOpLease, _, _>(
            None,
            &self.cleanup_debt,
            self.cleanup_not_before.as_deref(),
            self.pending_skill(),
        )
    }

    // formal: core — Check the original numbered custody, ready time, pending skill origin and ordinary expiry. | agent_work::settlement::pending_skill_due
    pub fn skill_is_due(&self, now: &str) -> bool {
        pending_skill_due(
            self.op_lease.as_ref(),
            &self.ready_at,
            now,
            self.pending_skill().and_then(|skill| skill.origin.as_ref()),
            self.lease.as_ref().map(|lease| lease.expires_at.as_str()),
        )
    }

    /// Acquire a claim for the persisted pending skill without changing its effect identity.
    // formal: open — Prove admission and preserved refusal order before the lease write.
    pub fn claim_skill(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        if holder.trim().is_empty()
            || cma_types::seconds_from_rfc3339(now)
                .zip(cma_types::seconds_from_rfc3339(&expires_at))
                .is_none_or(|(now, expires)| now >= expires)
            || !self.skill_is_due(now)
        {
            return Err(SandboxModelError::invalid_value("agent.work.skill_lease"));
        }
        self.assign_lease(holder, expires_at)
    }

    pub fn settle(&mut self, ready_at: String) {
        self.ready_at = ready_at;
        self.attempts = 0;
        self.lease = None;
        self.cleanup_not_before = None;
        self.op_lease = None;
    }

    // formal: open — Prove cleared and retained receipts according to Home custody.
    pub fn retire_runtime_effects(&mut self, retained_home: bool) {
        self.original_open = None;
        if retained_home {
            self.receipts
                .retain(|receipt| receipt.effect != AgentEffect::OpenConversation);
            self.cleanup_debt.retain(|debt| !debt.is_open());
        } else {
            self.receipts.clear();
            self.cleanup_debt.clear();
        }
    }

    // formal: open — Prove warm-conversation, linked installation and resolved-material refusal order.
    pub fn validate_resolved_skills(
        &self,
        references: &[SkillRef],
    ) -> Result<(), SandboxModelError> {
        if self.warm_conversation_id.as_ref().is_some_and(|id| {
            id.trim().is_empty()
                || id.len() > 512
                || id.trim() != id
                || id.chars().any(char::is_control)
        }) {
            return Err(SandboxModelError::invalid_value(
                "agent.work.warm_conversation_id",
            ));
        }
        crate::agent_skill_records::validate_installations(self, references)?;
        let Some(material) = &self.resolved_skills else {
            return Ok(());
        };
        if material.len() > 32
            || material.len() != references.len()
            || !references.iter().zip(material).all(|(reference, skill)| {
                reference.source == skill.source
                    && reference.id == skill.id
                    && skill.validate().is_ok()
            })
        {
            return Err(SandboxModelError::invalid_value(
                "agent.work.resolved_skills",
            ));
        }
        Ok(())
    }

    /// A retained receiver may have accepted work before operation leases existed.
    /// Leave room for the next work fence in signed durable storage.
    // formal: core — Pass the actual retained operation and next work fences plus the candidate. | agent_work::fence::work_control_fence
    pub fn control_fence(&self, successor: u64) -> Option<u64> {
        work_control_fence(self.operation_fence, self.next_fence, successor)
    }

    // formal: core — Apply the checked fence assignment and exact holder and expiry. | agent_work::fence::ordinary_work_assignment
    fn assign_lease(
        &mut self,
        holder: String,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        let (fence, next, holder, expires_at) =
            ordinary_work_assignment(self.next_fence, holder, expires_at)
                .ok_or_else(|| SandboxModelError::invalid_value("agent.work.next_fence"))?;
        self.next_fence = next;
        self.lease = Some(AgentWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(fence)
    }

    // formal: core — Pass the original ordinary lease holder and fence. | agent_work::fence::ordinary_work_owner_matches
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        ordinary_work_owner_matches(
            self.lease.as_ref().map(|lease| (lease.holder.as_str(), lease.fence)),
            holder,
            fence,
        )
    }

    // formal: core — Apply the checked custody, counter and exact reschedule. | agent_work::fence::ordinary_work_retry
    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        let (attempts, ready_at) = ordinary_work_retry(
            self.lease.as_ref().map(|lease| (lease.holder.as_str(), lease.fence)),
            holder,
            fence,
            self.attempts,
            ready_at,
            "agent.work.fence",
            "agent.work.attempts",
        )?;
        self.attempts = attempts;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}
