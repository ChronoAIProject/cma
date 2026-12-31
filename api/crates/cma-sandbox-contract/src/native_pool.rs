//! Persisted identity of the Claim and the members observed before cleanup.
use cma_runtime_wire::agent_sandbox::{model::dns_label, pool::claim::NativePoolClaim};
use cma_runtime_wire::home_request_equality::{same_native_pool_claim, RetainedHomeRequest};
use serde::{Deserialize, Serialize};

use crate::native_authority::{cleanup_decision, ClaimField, CleanupRefusal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_pool_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolMember {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub pvc_uid: Option<String>,
    pub name: String,
    pub uid: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl NativePoolMember {
    // Rule — Preserve the given member name, pod UID and optional storage UID without swapping roles.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        cleanup_member_identity(name, identity, storage_identity, result)))]
    pub fn new(name: String, identity: String, storage_identity: Option<String>) -> Self {
        Self {
            pvc_uid: storage_identity,
            name,
            uid: identity,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolCleanup<Request> {
    pub request: Request,
    pub claim: Option<NativePoolClaim<Request>>,
    pub members: Vec<NativePoolMember>,
}

// Rule — Retain the original request, optional complete Claim and every ordered member identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == native_pool_cleanup_equal(prior, observed)))]
pub fn same_native_pool_cleanup<Request: RetainedHomeRequest>(
    prior: &NativePoolCleanup<Request>,
    observed: &NativePoolCleanup<Request>,
) -> bool {
    if !prior.request.matches_retained_request(&observed.request) {
        return false;
    }
    match (&prior.claim, &observed.claim) {
        (Some(a), Some(b)) => {
            if !same_native_pool_claim(a, b) {
                return false;
            }
        }
        (None, None) => {}
        _ => return false,
    }
    let left = prior.members.as_slice();
    let right = observed.members.as_slice();
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len() == right.len(),
            left@ == prior.members@,
            right@ == observed.members@,
            cleanup_roster_prefix(left@, right@, index as int),
        decreases left.len() - index
    ))]
    while index < left.len() {
        let a = &left[index];
        let b = &right[index];
        if a.name.as_str() != b.name.as_str()
            || a.uid.as_str() != b.uid.as_str()
            || match (&a.pvc_uid, &b.pvc_uid) {
                (Some(a), Some(b)) => a.as_str() != b.as_str(),
                (None, None) => false,
                _ => true,
            }
        {
            return false;
        }
        index += 1;
    }
    true
}

/// The provider validates its own request and constructs its public rejection.
pub trait CleanupRequest: Eq {
    type Error;
    fn validate_request(&self) -> Result<(), Self::Error>;
    /// Include every equality field in fixed order with explicit option and sequence boundaries.
    fn authority_fields(&self) -> Vec<ClaimField<'_>>;
    fn rejected(detail: &'static str) -> Self::Error;
}

impl<Request: CleanupRequest> NativePoolCleanup<Request> {
    // formal: core — The provider validates the current request and supplies fields to native_authority::cleanup_decision. | provider request port | The caller maps each refusal to its existing provider error. | native_authority::cleanup_decision
    pub fn validate(&self) -> Result<(), Request::Error> {
        self.request.validate_request()?;
        let recorded = self
            .claim
            .as_ref()
            .map(|claim| claim.request.authority_fields());
        let current = if recorded.is_some() {
            self.request.authority_fields()
        } else {
            Vec::new()
        };
        cleanup_decision(recorded.as_deref(), &current, &self.members).map_err(
            |reason| match reason {
                CleanupRefusal::InvalidAuthority => {
                    Request::rejected("native cleanup authority is invalid")
                }
                CleanupRefusal::RepeatedName => {
                    Request::rejected("native cleanup repeats a member name")
                }
            },
        )
    }
}

// Rule — A missing Claim permits only an empty roster, and each recorded member has bounded DNS labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_members(claim, members@)))]
pub fn valid_cleanup_members<Request>(
    claim: Option<&Request>,
    members: &[NativePoolMember],
) -> bool {
    if (claim.is_none() && !members.is_empty()) || members.len() > 16 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            claim.is_some() || members.len() == 0,
            members.len() <= 16,
            index <= members.len(),
            cleanup_labels_prefix(members@, index as int),
        decreases members.len() - index
    ))]
    while index < members.len() {
        if !valid_cleanup_member(&members[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Each member has a DNS-valid name and UID, and the optional PVC identity follows the same grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_member_labels(member)))]
pub fn valid_cleanup_member(member: &NativePoolMember) -> bool {
    dns_label(member.name.as_str())
        && dns_label(member.uid.as_str())
        && match &member.pvc_uid {
            Some(uid) => dns_label(uid.as_str()),
            None => true,
        }
}

// Rule — No two roster entries refer to the same member name, regardless of either UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_names_distinct(members@)))]
pub fn unique_member_names(members: &[NativePoolMember]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= members.len(),
            cleanup_distinct_prefix(members@, index as int),
        decreases members.len() - index
    ))]
    while index < members.len() {
        if !fresh_member_name(members, index) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires index < members.len()
    ensures result == cleanup_name_new(members@, index as int, index as int)
))]
fn fresh_member_name(members: &[NativePoolMember], index: usize) -> bool {
    let mut previous = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            previous <= index < members.len(),
            cleanup_name_new(members@, index as int, previous as int),
        decreases index - previous
    ))]
    while previous < index {
        if same_cleanup_name(members, index, previous) {
            return false;
        }
        previous += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires index < members.len(), previous < index
    ensures result == cleanup_name_matches(members@, index as int, previous as int)
))]
fn same_cleanup_name(members: &[NativePoolMember], index: usize, previous: usize) -> bool {
    members[index].name.as_str() == members[previous].name.as_str()
}
