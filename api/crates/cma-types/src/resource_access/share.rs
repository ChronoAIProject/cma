#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_spec.rs");
use serde::{Deserialize, Serialize};

use crate::{AgentId, SandboxId, SubjectId};

use super::interaction::{safe, valid_share, Grant, SafetyError, ScopeFacts, ShareFacts};
use super::{ResourceActor, ResourceOwner, ResourceScope};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ResourceSelector {
    Agent { agent_id: AgentId },
    Sandbox { sandbox_id: SandboxId },
}

impl ResourceSelector {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == covers_scope(self, scope)))]
    pub fn covers(&self, scope: &ResourceScope) -> bool {
        match self {
            Self::Agent { agent_id } => scope.agent_id.as_ref() == Some(agent_id),
            Self::Sandbox { sandbox_id } => &scope.sandbox_id == sandbox_id,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ShareMode {
    View,
    ViewWrite,
    OrgRoles,
}

/// Stored separately from existing resource aggregates. A share is an access
/// grant; it cannot transfer ownership, rewrite origin, or change profile pins.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ResourceShare {
    pub id: String,
    pub owner: ResourceOwner,
    pub selector: ResourceSelector,
    /// Legacy organization grant; empty for an Agent share link.
    pub target_org_id: SubjectId,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub link: Option<super::AgentShareLink>,
    pub mode: ShareMode,
    pub issuer_actor: ResourceActor,
    pub created_at: String,
    pub revoked_at: Option<String>,
    pub revision: u64,
}

impl ResourceShare {
    /// Run against current server evidence before creating/updating a grant.
    /// The policy repeats this condition on interaction after admission.
    // formal: core — Return NotFound for invalid or mismatched shares first. Require isolation or a qualifying active sandbox grant for interactive access. | resource_access::interaction::safe
    pub fn require_safe_interaction(
        &self,
        scope: &ResourceScope,
        current_shares: &[Self],
    ) -> Result<(), super::AccessError> {
        let facts = ScopeFacts {
            owner: person_id(&scope.owner),
            sandbox: scope.sandbox_id.as_str(),
            covers: self.selector.covers(scope),
            isolation: scope.sharing_isolation,
        };
        let current: Vec<_> = current_shares.iter().map(Self::grant).collect();
        safe(self.grant(), facts, &current).map_err(|error| match error {
            SafetyError::NotFound => super::AccessError::NotFound,
            SafetyError::UnsafeInteractiveShare => super::AccessError::UnsafeInteractiveShare,
        })
    }

    // formal: core — Keep validity and revocation separate and attach a sandbox ID only to whole-sandbox grants. | resource_access::share::project_interaction_grant
    fn grant(&self) -> Grant<'_> {
        project_interaction_grant(self, self.validate())
    }

    // formal: core — Check owner, issuer, recipient mode, revision, chronological timestamps and selector ID. | resource_access::interaction::valid_share
    pub fn validate(&self) -> bool {
        let person = person_id(&self.owner);
        let (agent, selected) = match &self.selector {
            ResourceSelector::Agent { agent_id } => (true, agent_id.as_str()),
            ResourceSelector::Sandbox { sandbox_id } => (false, sandbox_id.as_str()),
        };
        let target = self.target_org_id.as_str();
        valid_share(ShareFacts {
            id_trimmed: self.id.trim().len(),
            person,
            owner_trimmed: person.map_or(0, |s| s.trim().len()),
            issuer: self.issuer_actor.ordinary_subject().map(SubjectId::as_str),
            agent,
            selector_trimmed: selected.trim().len(),
            target_bytes: target.len(),
            target_trimmed: target.trim().len(),
            mode: self.mode,
            link_valid: self.link.as_ref().map(super::AgentShareLink::validate),
            revision: self.revision,
            created: crate::seconds_from_rfc3339(&self.created_at),
            revoked: self.revoked_at.as_deref().map(crate::seconds_from_rfc3339),
        })
    }
}

// Rule — Forward the validation result and preserve the exact owner, selector, target, mode, link and revocation facts.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures interaction_grant_projection(share, valid, r)))]
pub fn project_interaction_grant(share: &ResourceShare, valid: bool) -> Grant<'_> {
    Grant {
        valid,
        owner: person_id(&share.owner),
        sandbox: match &share.selector {
            ResourceSelector::Agent { .. } => None,
            ResourceSelector::Sandbox { sandbox_id } => Some(sandbox_id.as_str()),
        },
        target: share.target_org_id.as_str(),
        mode: share.mode,
        link: share.link.is_some(),
        revoked: share.revoked_at.is_some(),
    }
}

// A valid grant can only have a person owner. An organization scope
// therefore cannot match the owner of a valid candidate.
// Rule — Borrow the person identifier or report the organization tag as absence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures interaction_person_projection(owner, r)))]
pub fn person_id(owner: &ResourceOwner) -> Option<&str> {
    match owner {
        ResourceOwner::Person { subject } => Some(subject.as_str()),
        ResourceOwner::Organization { .. } => None,
    }
}

/// Supplied from current server-side isolation evidence, never a share DTO or
/// a count of Agents. Worktrees and separate homes are not isolation evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharingIsolation {
    Unproved,
    IndependentlyIsolated,
}

#[cfg(test)]
#[path = "share_projection_tests.rs"]
mod share_projection_tests;
