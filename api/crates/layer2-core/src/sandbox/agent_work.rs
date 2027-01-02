use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::ids::{AgentId, SkillId};
use crate::profiles::{SkillRef, SkillSource};

use super::SandboxModelError;

/// Immutable skill selection admitted with the first home-materialization intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedAgentSkill {
    pub source: SkillSource,
    pub id: SkillId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    pub archive_sha256: String,
}

impl ResolvedAgentSkill {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEffect {
    AddWorktree,
    MaterializeHome,
    OpenConversation,
    #[serde(alias = "ensure_process_closed")]
    CloseProcess,
    RemoveHome,
    RemoveWorktree,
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
    pub fn is_process_effect(&self) -> bool {
        matches!(
            self.effect,
            AgentEffect::OpenConversation | AgentEffect::CloseProcess
        )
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

    pub fn is_open(&self) -> bool {
        self.effect == AgentEffect::OpenConversation
    }

    // formal: core — Name the one open effect to the rule. | sandbox::retirement_debt_rules::effect_is_retirement_local
    pub fn is_retirement_local(&self) -> bool {
        super::retirement_debt_rules::effect_is_retirement_local(self.effect)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalOpenReceipt {
    step: OriginalOpenKind,
    pub operation_id: String,
    pub request_sha256: String,
    pub completed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup: Option<OriginalStartup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginalStartup {
    operation_id: String,
    originating_fence: u64,
    conversation_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum OriginalOpenKind {
    #[serde(rename = "open_conversation")]
    Open,
}

impl OriginalOpenReceipt {
    /// Keep the persisted receipt layout used for recovery admission fingerprints.
    pub fn new(operation_id: String, request_sha256: String, completed_at: String) -> Self {
        Self {
            step: OriginalOpenKind::Open,
            operation_id,
            request_sha256,
            completed_at,
            startup: None,
        }
    }

    /// Bind the original publication to its admitted operation and retained conversation.
    pub fn from_startup(
        operation_id: String,
        originating_fence: u64,
        proof: &crate::sandbox::store::AgentStartupReady,
        completed_at: String,
    ) -> Option<Self> {
        if !cma_operation_runner::original_open::original_open_receipt_start(
            proof.authority_fence,
            originating_fence,
            proof.runtime_generation,
        ) {
            return None;
        }
        let receipt = Self {
            step: OriginalOpenKind::Open,
            operation_id: proof.effect_key.clone(),
            request_sha256: proof.open_request_sha256.clone(),
            completed_at,
            startup: Some(OriginalStartup {
                operation_id,
                originating_fence,
                conversation_id: proof.conversation_id.clone(),
            }),
        };
        receipt
            .matches(&proof.agent_id, &proof.conversation_id)
            .then_some(receipt)
    }

    // formal: open — Validate the recorded digest/time and check exactly the numbered or historical Open identity. | cma_operation_runner::original_open::{original_open_receipt_validation, original_open_receipt_identity}
    pub(in crate::sandbox) fn matches(&self, agent_id: &AgentId, conversation_id: &str) -> bool {
        use cma_operation_runner::original_open::{
            NumberedOpenReceipt, OriginalOpenIdentity, original_open_receipt_identity,
            original_open_receipt_validation,
        };

        original_open_receipt_validation(&self.request_sha256, &self.completed_at, || {
            match &self.startup {
                Some(startup) => {
                    let expected = crate::operation_keys::DeterministicKeyTree::new(
                        agent_id.as_str(),
                        &startup.operation_id,
                        startup.originating_fence,
                    )
                    .supervisor_operation_key("open_agent_complete");
                    original_open_receipt_identity(
                        &self.operation_id,
                        conversation_id,
                        OriginalOpenIdentity::Numbered(NumberedOpenReceipt {
                            origin: startup.originating_fence,
                            admitted_operation_nonblank: cma_types::nonblank(&startup.operation_id),
                            conversation_nonblank: cma_types::nonblank(&startup.conversation_id),
                            conversation: &startup.conversation_id,
                            expected_effect: expected.as_str(),
                        }),
                    )
                }
                None => original_open_receipt_identity(
                    &self.operation_id,
                    conversation_id,
                    OriginalOpenIdentity::Legacy(&format!("agent:{agent_id}:open:v1")),
                ),
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkState {
    /// Immutable admission evidence; abandoned worktree data is retained until parent retirement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktree_recoveries: Vec<super::AgentWorktreeRecovery>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_skills: Vec<super::AgentSkillInstallation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_conversation_id: Option<String>,
    #[serde(skip)]
    pub(super) op_lease: Option<super::lifecycle::ActiveOpLease>,
    #[serde(skip)]
    pub(super) operation_fence: u64,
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

    pub fn pending_skill(&self) -> Option<&super::AgentSkillInstallation> {
        self.live_skills
            .last()
            .filter(|skill| skill.status == super::AgentSkillInstallStatus::Pending)
    }

    pub fn is_settled(&self) -> bool {
        self.op_lease.is_none() && self.is_settled_except_operation_lease()
    }

    pub(super) fn is_settled_except_operation_lease(&self) -> bool {
        self.cleanup_debt.is_empty()
            && self.cleanup_not_before.is_none()
            && self.pending_skill().is_none()
    }

    pub fn skill_is_due(&self, now: &str) -> bool {
        self.op_lease.is_none()
            && self.ready_at.as_str() <= now
            && self
                .pending_skill()
                .is_some_and(|skill| skill.origin.is_some())
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= now)
    }

    /// Acquire a claim for the persisted pending skill without changing its effect identity.
    pub fn claim_skill(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        if holder.trim().is_empty()
            || crate::seconds_from_rfc3339(now)
                .zip(crate::seconds_from_rfc3339(&expires_at))
                .is_none_or(|(now, expires)| now >= expires)
            || !self.skill_is_due(now)
        {
            return Err(SandboxModelError::invalid_value("agent.work.skill_lease"));
        }
        self.assign_lease(holder, expires_at)
    }

    // formal: open — Install the Sandbox Domain settlement fields, preserving the retained
    // work evidence. The direct witness is agent_work_settlement_releases_only_the_original_work_slots.
    pub fn settle(&mut self, ready_at: String) {
        let settled = cma_sandbox_domain::agent_transition::agent_work_settlement(ready_at);
        self.ready_at = settled.ready_at;
        self.attempts = settled.attempts;
        self.lease = settled.lease;
        self.cleanup_not_before = settled.cleanup_not_before;
        self.op_lease = settled.op_lease;
    }

    pub(super) fn retire_runtime_effects(&mut self, retained_home: bool) {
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
        super::agent_live_skills::validate_installations(self, references)?;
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
    pub fn control_fence(&self, successor: u64) -> Option<u64> {
        let fence = successor
            .max(self.operation_fence.checked_add(1)?)
            .max(self.next_fence);
        (self.next_fence != 0 && fence < i64::MAX as u64).then_some(fence)
    }

    fn assign_lease(
        &mut self,
        holder: String,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        let fence = self.next_fence;
        self.next_fence = fence
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.work.next_fence"))?;
        self.lease = Some(AgentWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(fence)
    }

    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(SandboxModelError::invalid_value("agent.work.fence"));
        }
        self.attempts = self
            .attempts
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.work.attempts"))?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn agent_work_settlement_releases_only_the_original_work_slots() {
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let mut work = AgentWorkState::settled("earlier".into());
    work.attempts = 4;
    work.next_fence = 7;
    work.operation_fence = 6;
    work.pre_restart_command_order = Some(3);
    work.warm_conversation_id = Some("retained chat".into());
    work.cleanup_debt = vec![AgentCleanupDebt::worktree(
        "original".into(),
        "a".repeat(64),
    )];
    work.lease = Some(AgentWorkLease {
        holder: "member".into(),
        fence: 5,
        expires_at: "later".into(),
    });
    work.cleanup_not_before = Some("later".into());
    work.op_lease = Some(
        ActiveOpLease::successor(
            None,
            "open".into(),
            MajorOpKind::StartAgent,
            "member".into(),
            1,
        )
        .unwrap(),
    );
    let mut expected = work.clone();
    expected.ready_at = "settled".into();
    expected.attempts = 0;
    expected.lease = None;
    expected.cleanup_not_before = None;
    expected.op_lease = None;
    work.settle("settled".into());
    assert_eq!(work, expected);
}
