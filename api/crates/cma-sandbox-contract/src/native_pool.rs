//! Persisted identity of the Claim and the members observed before cleanup.
use cma_runtime_wire::agent_sandbox::{model::dns_label, pool::claim::NativePoolClaim};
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

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolCleanup<Request> {
    pub request: Request,
    pub claim: Option<NativePoolClaim<Request>>,
    pub members: Vec<NativePoolMember>,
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NativeClaimAuthority<'a> {
    pub generation: u64,
    pub home: &'a cma_runtime_wire::home_volume::HomeVolumePolicy,
    pub template_home: &'a cma_runtime_wire::home_volume::HomeVolumePolicy,
    pub digest: &'a str,
    pub service_account: &'a str,
    pub runtime_class: Option<&'a str>,
    pub pull_secrets: &'a [&'a str],
    pub provider_names: &'a [&'a str],
}

/// Rule — After the original spec, network and Home checks, accept only a positive generation, exact Home policy, canonical digest and valid provider labels.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    native_claim_authority_result(authority, valid),
))]
pub fn native_claim_authority_valid(authority: NativeClaimAuthority<'_>) -> bool {
    let home = authority.home;
    let template = authority.template_home;
    authority.generation > 0
        && home.mode as u8 == template.mode as u8
        && home.capacity_gib == template.capacity_gib
        && home.storage_class.as_str() == template.storage_class.as_str()
        && home.template_name.as_str() == template.template_name.as_str()
        && home.template_generation.as_str() == template.template_generation.as_str()
        && cma_runtime_wire::provider_finality::digest(authority.digest)
        && dns_label(authority.service_account)
        && match authority.runtime_class {
            Some(class) => dns_label(class),
            None => true,
        }
        && cma_runtime_wire::agent_sandbox::model::dns_label_list(authority.pull_secrets)
        && cma_runtime_wire::agent_sandbox::model::dns_label_list(authority.provider_names)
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
        let mut previous = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                previous <= index < members.len(),
                cleanup_distinct_prefix(members@, index as int),
                cleanup_name_new(members@, index as int, previous as int),
                previous < index && cleanup_name_new(members@, index as int, index as int)
                    ==> !cleanup_name_matches(members@, index as int, previous as int),
            decreases index - previous
        ))]
        while previous < index {
            if members[index].name.as_str() == members[previous].name.as_str() {
                return false;
            }
            previous += 1;
        }
        index += 1;
    }
    true
}
