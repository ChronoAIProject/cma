#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_spec.rs");
use serde::{Deserialize, Serialize};

use crate::{AgentId, SandboxId, SubjectId};

use super::interaction::{safe, valid_share, Grant, SafetyError, ScopeFacts, ShareFacts};
use super::{ResourceActor, ResourceOwner, ResourceScope};
#[allow(unused_imports)]
use crate::text::proof_annotations::*;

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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures safe_interaction_result(self, scope, current_shares@, r)))]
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
        let mut current = Vec::with_capacity(current_shares.len());
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index == current@.len() <= current_shares@.len(),
                forall |i: int| 0 <= i < index ==> share_grant(&current_shares@[i], #[trigger] current@[i]),
            decreases current_shares.len() - index
        ))]
        while index < current_shares.len() {
            current.push(grant(&current_shares[index]));
            index += 1;
        }
        let candidate = grant(self);
        let result = safe(candidate, facts, &current);
        proof! {
            if candidate.valid {
                assert(self.owner is Person);
                assert(super::interaction::same_owner(candidate.owner, facts.owner)
                    == person_matches(&self.owner, &scope.owner));
                assert forall |i: int| 0 <= i < current@.len() implies
                    super::interaction::supports(candidate, facts.sandbox, #[trigger] current@[i])
                    == support_share(self, scope, &current_shares@[i]) by {
                    assert(share_grant(&current_shares@[i], current@[i]));
                    if current@[i].valid {
                        assert(current_shares@[i].owner is Person);
                    }
                }
                if exists |i: int| 0 <= i < current@.len()
                    && super::interaction::supports(candidate, facts.sandbox, #[trigger] current@[i]) {
                    let i = choose |i: int| 0 <= i < current@.len()
                        && super::interaction::supports(candidate, facts.sandbox, #[trigger] current@[i]);
                    assert(support_share(self, scope, &current_shares@[i]));
                }
                if exists |i: int| 0 <= i < current_shares@.len()
                    && support_share(self, scope, &(#[trigger] current_shares@[i])) {
                    let i = choose |i: int| 0 <= i < current_shares@.len()
                        && support_share(self, scope, &(#[trigger] current_shares@[i]));
                    assert(super::interaction::supports(candidate, facts.sandbox, current@[i]));
                }
            }
        }
        match result {
            Ok(()) => Ok(()),
            Err(SafetyError::NotFound) => Err(super::AccessError::NotFound),
            Err(SafetyError::UnsafeInteractiveShare) => {
                Err(super::AccessError::UnsafeInteractiveShare)
            }
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures resource_share_validation(self, r)))]
    pub fn validate(&self) -> bool {
        let person = person_id(&self.owner);
        let (agent, selected) = match &self.selector {
            ResourceSelector::Agent { agent_id } => (true, agent_id.as_str()),
            ResourceSelector::Sandbox { sandbox_id } => (false, sandbox_id.as_str()),
        };
        let target = self.target_org_id.as_str();
        proof! {
            assert(target@ == self.target_org_id.0@);
            assert(selected@ == (match self.selector {
                ResourceSelector::Agent { agent_id } => agent_id.0@,
                ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@,
            }));
        }
        let issuer = self.issuer_actor.ordinary_subject().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (&str) => ensures out@ == subject.0@))]
            |subject: &SubjectId| subject.as_str(),
        );
        let link_valid = self.link.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: bool => ensures out == super::share_links::share_link_valid(link)))]
            |link: &super::AgentShareLink| link.validate(),
        );
        let revoked = self.revoked_at.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (Option<u64>) => ensures crate::clock::checked::timestamp(vstd::utf8::encode_utf8(stamp@), out)))]
            |stamp: &String| crate::seconds_from_rfc3339(stamp.as_str()),
        );
        let owner_trimmed = match person {
            Some(text) if crate::text::nonblank(text) => 1,
            _ => 0,
        };
        proof! {
            let original = super::ordinary_subject_spec(&self.issuer_actor);
            assert(issuer.is_some() == original.is_some());
            assert(issuer.is_some() ==> issuer->Some_0@ == original->Some_0.0@);
            assert((owner_trimmed > 0 && person.is_some() && issuer.is_some()
                && person->Some_0@ == issuer->Some_0@) == (match self.owner {
                ResourceOwner::Person { subject } => crate::text::has_non_whitespace(subject.0@)
                    && original.is_some() && original->Some_0.0@ == subject.0@,
                ResourceOwner::Organization { .. } => false,
            })) by {
                if let ResourceOwner::Person { subject } = self.owner {
                    if subject.0@.len() == 0 {
                        assert(!crate::text::has_non_whitespace(subject.0@));
                    }
                }
            }
        }
        let created = crate::seconds_from_rfc3339(self.created_at.as_str());
        let permission = ShareFacts {
            id_trimmed: if crate::text::nonblank(self.id.as_str()) {
                1
            } else {
                0
            },
            person,
            owner_trimmed,
            issuer,
            agent,
            selector_trimmed: if crate::text::nonblank(selected) {
                1
            } else {
                0
            },
            target_bytes: crate::text::byte_len(target),
            target_trimmed: if crate::text::nonblank(target) { 1 } else { 0 },
            mode: self.mode,
            link_valid,
            revision: self.revision,
            created,
            revoked,
        };
        let valid = valid_share(permission);
        proof! {
            assert(share_timestamps(self, created, revoked));
            assert forall |c: Option<u64>, r: Option<Option<u64>>|
                #[trigger] share_timestamps(self, c, r) implies c == created && r == revoked by {}
            assert((exists |c: Option<u64>, r: Option<Option<u64>>|
                #[trigger] share_timestamps(self, c, r) && chronological(c, r))
                == chronological(created, revoked)) by {
                if chronological(created, revoked) {
                    assert(share_timestamps(self, created, revoked) && chronological(created, revoked));
                }
            }
            assert(valid == (share_structure(self) && chronological(created, revoked)));
        }
        valid
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures share_grant(share, r)))]
pub fn grant(share: &ResourceShare) -> Grant<'_> {
    project_interaction_grant(share, share.validate())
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
