//! Retained Sandbox rotation identity and checkpoint-accounting evidence.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use cma_types::{
    seconds_from_rfc3339, AgentId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorktreeId,
};

use crate::agent::Agent;
use crate::agent_connection_rules::reconnect_incarnation;
use crate::binding::validation::valid_sha256;
use crate::checkpoint::SandboxCheckpointRef;
use crate::SandboxModelError;

pub struct SandboxRotationSourceView<'a> {
    pub id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub profile_id: &'a SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: &'a str,
}

pub trait SandboxRotationSource {
    fn rotation_identity_source(&self) -> SandboxRotationSourceView<'_>;
}

/// Stable lineage that must survive replacement of the runtime itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRotationAgentIdentity {
    pub agent_id: AgentId,
    pub workspace_id: WorkspaceId,
    pub worktree_id: WorktreeId,
    pub conversation_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "SandboxRotationAgentIdentity", rename = "SandboxRotationAgentIdentity", deny_unknown_fields)]
struct SandboxRotationAgentIdentityWire {
    agent_id: AgentId,
    workspace_id: WorkspaceId,
    worktree_id: WorktreeId,
    conversation_id: String,
}

impl Serialize for SandboxRotationAgentIdentity {
    // formal: no decision — Encode the original Agent and conversation fields through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SandboxRotationAgentIdentityWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxRotationAgentIdentity {
    // formal: no decision — Decode the original Agent and conversation fields through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SandboxRotationAgentIdentityWire::deserialize(deserializer)
    }
}

/// Sandbox, profile, and live-agent identities held across a rotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRotationIdentity {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub profile_id: SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: String,
    pub agents: Vec<SandboxRotationAgentIdentity>,
}

impl SandboxRotationIdentity {
    // formal: open — Prove retained identity, order and unique participants.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let mut agent_ids = BTreeSet::new();
        let mut conversation_ids = BTreeSet::new();
        let mut previous_agent: Option<&AgentId> = None;
        if self.sandbox_id.as_str().trim().is_empty()
            || self.owner.as_str().trim().is_empty()
            || self.profile_id.as_str().trim().is_empty()
            || self.profile_revision == 0
            || !valid_sha256(&self.profile_digest)
        {
            return Err(invalid_rotation_identity());
        }
        for agent in &self.agents {
            if agent.agent_id.as_str().trim().is_empty()
                || agent.workspace_id.as_str().trim().is_empty()
                || agent.worktree_id.as_str().trim().is_empty()
                || agent.conversation_id.trim().is_empty()
                || agent.conversation_id.len() > 512
                || previous_agent.is_some_and(|previous| previous >= &agent.agent_id)
                || !agent_ids.insert(&agent.agent_id)
                || !conversation_ids.insert(agent.conversation_id.as_str())
            {
                return Err(invalid_rotation_identity());
            }
            previous_agent = Some(&agent.agent_id);
        }
        Ok(())
    }

    /// Capture canonical identity without retaining prompts, logs, or credentials.
    // formal: open — Prove exact live identity capture and parent refusal.
    pub fn capture(
        sandbox: &impl SandboxRotationSource,
        agents: &[Agent],
    ) -> Result<Self, SandboxModelError> {
        let sandbox = sandbox.rotation_identity_source();
        let mut identities = Vec::new();
        let mut agent_ids = BTreeSet::new();
        let mut conversation_ids = BTreeSet::new();
        for agent in agents {
            if &agent.sandbox_id != sandbox.id {
                return Err(invalid_rotation_identity());
            }
            if !agent.status.is_live() {
                continue;
            }
            let Some((conversation_id, _)) = reconnect_incarnation(
                agent.conversation.conversation_id.as_deref(),
                agent.conversation.runtime_generation,
            ) else {
                return Err(invalid_rotation_identity());
            };
            if !agent_ids.insert(&agent.id) || !conversation_ids.insert(conversation_id) {
                return Err(invalid_rotation_identity());
            }
            identities.push(SandboxRotationAgentIdentity {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
                conversation_id: conversation_id.into(),
            });
        }
        identities.sort_by(|left, right| left.agent_id.cmp(&right.agent_id));
        let identity = Self {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            profile_id: sandbox.profile_id.clone(),
            profile_revision: sandbox.profile_revision,
            profile_digest: sandbox.profile_digest.to_string(),
            agents: identities,
        };
        identity.validate()?;
        Ok(identity)
    }

    /// Verify that replacement changed runtime authority but no durable identity.
    // formal: open — Prove full live identity equality after capture.
    pub fn preserved_by(&self, sandbox: &impl SandboxRotationSource, agents: &[Agent]) -> bool {
        Self::capture(sandbox, agents).as_ref() == Ok(self)
    }
}

/// Persistable rotation counters; the checkpoint time is the idempotency boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRotationAccounting {
    pub rotations: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxRotationAccountingOutcome {
    AlreadyAccounted,
    Accounted { rotations: u32 },
}

impl SandboxRotationAccounting {
    // formal: open — Prove retained counter and parseable boundary consistency.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if (self.rotations == 0) != self.rotated_at.is_none()
            || self
                .rotated_at
                .as_deref()
                .is_some_and(|value| seconds_from_rfc3339(value).is_none())
        {
            return Err(invalid_rotation_accounting());
        }
        Ok(())
    }

    /// Count a completed checkpoint boundary exactly once across worker replay.
    // formal: open — Prove account uses the validated checkpoint boundary unchanged.
    pub fn account(
        &mut self,
        checkpoint: &SandboxCheckpointRef,
    ) -> Result<SandboxRotationAccountingOutcome, SandboxModelError> {
        self.validate()?;
        checkpoint.validate()?;
        self.account_at(&checkpoint.sealed_at)
    }

    // formal: open — Prove unchanged replay, monotonic boundaries and checked count succession.
    pub fn account_at(
        &mut self,
        boundary: &str,
    ) -> Result<SandboxRotationAccountingOutcome, SandboxModelError> {
        self.validate()?;
        if seconds_from_rfc3339(boundary).is_none() {
            return Err(invalid_rotation_accounting());
        }
        if self.rotated_at.as_deref() == Some(boundary) {
            return Ok(SandboxRotationAccountingOutcome::AlreadyAccounted);
        }
        if self
            .rotated_at
            .as_deref()
            .is_some_and(|previous| seconds_from_rfc3339(previous) > seconds_from_rfc3339(boundary))
        {
            return Err(invalid_rotation_accounting());
        }
        self.rotations = self
            .rotations
            .checked_add(1)
            .ok_or_else(invalid_rotation_accounting)?;
        self.rotated_at = Some(boundary.into());
        Ok(SandboxRotationAccountingOutcome::Accounted {
            rotations: self.rotations,
        })
    }
}

const fn invalid_rotation_identity() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.rotation.identity")
}

const fn invalid_rotation_accounting() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.rotation.accounting")
}
