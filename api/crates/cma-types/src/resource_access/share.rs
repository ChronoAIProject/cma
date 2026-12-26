#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_spec.rs");
use serde::{Deserialize, Serialize};

use crate::{AgentId, SandboxId, SubjectId};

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
    pub fn require_safe_interaction(
        &self,
        scope: &ResourceScope,
        current_shares: &[Self],
    ) -> Result<(), super::AccessError> {
        if !self.validate() || self.owner != scope.owner || !self.selector.covers(scope) {
            return Err(super::AccessError::NotFound);
        }
        if self.link.is_some()
            || self.mode == ShareMode::View
            || matches!(self.selector, ResourceSelector::Sandbox { .. })
            || scope.sharing_isolation == SharingIsolation::IndependentlyIsolated
            || current_shares.iter().any(|share| {
                share.validate()
                    && share.owner == self.owner
                    && share.target_org_id == self.target_org_id
                    && share.mode == ShareMode::OrgRoles
                    && share.revoked_at.is_none()
                    && matches!(&share.selector, ResourceSelector::Sandbox { sandbox_id }
                        if sandbox_id == &scope.sandbox_id)
            })
        {
            Ok(())
        } else {
            Err(super::AccessError::UnsafeInteractiveShare)
        }
    }

    pub fn validate(&self) -> bool {
        let ResourceOwner::Person { subject } = &self.owner else {
            return false;
        };
        !self.id.trim().is_empty()
            && !subject.as_str().trim().is_empty()
            && self.issuer_actor.ordinary_subject() == Some(subject)
            && match &self.link {
                Some(link) => {
                    self.target_org_id.as_str().is_empty()
                        && matches!(self.selector, ResourceSelector::Agent { .. })
                        && matches!(self.mode, ShareMode::View | ShareMode::ViewWrite)
                        && link.validate()
                }
                None => {
                    !self.target_org_id.as_str().trim().is_empty()
                        && self.mode != ShareMode::ViewWrite
                }
            }
            && self.revision > 0
            && self.revision <= i64::MAX as u64
            && crate::seconds_from_rfc3339(&self.created_at).is_some()
            && self.revoked_at.as_ref().is_none_or(|time| {
                crate::seconds_from_rfc3339(time).is_some_and(|revoked| {
                    Some(revoked) >= crate::seconds_from_rfc3339(&self.created_at)
                })
            })
            && match &self.selector {
                ResourceSelector::Agent { agent_id } => !agent_id.as_str().trim().is_empty(),
                ResourceSelector::Sandbox { sandbox_id } => !sandbox_id.as_str().trim().is_empty(),
            }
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
