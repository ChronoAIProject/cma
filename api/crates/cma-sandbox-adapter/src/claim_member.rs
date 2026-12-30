use kube::{api::DynamicObject, ResourceExt};

use crate::{NativeOwnerReference, NATIVE_POOL_API_VERSION};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_member_spec.rs");

/// The retained Claim and member identities used during adoption and cleanup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimMemberIdentity<'a> {
    pub namespace: &'a str,
    pub member_name: Option<&'a str>,
    pub claim_name: &'a str,
    pub claim_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedClaimMember<'a> {
    pub namespace: Option<&'a str>,
    pub name: &'a str,
    pub uid: Option<&'a str>,
    pub resource_version: Option<&'a str>,
    pub terminating: bool,
    pub sole_owner: Option<NativeOwnerReference<'a>>,
}

/// Read the live member attribution from the Kubernetes object.
// formal: blocked — Require a live member with the admitted Claim owner and write fence. | Kubernetes metadata boundary | ResourceExt supplies the member identity and owner references. The final ownership check uses the proved rule. | claim_member_authority_requires_live_identity_and_one_exact_controller
pub fn claim_member_owned(member: &DynamicObject, claim: ClaimMemberIdentity<'_>) -> bool {
    let sole_owner = match member.owner_references() {
        [owner] => Some(NativeOwnerReference {
            api_version: &owner.api_version,
            kind: &owner.kind,
            controller: owner.controller,
            name: &owner.name,
            uid: &owner.uid,
        }),
        _ => None,
    };
    claim_member_matches(
        ObservedClaimMember {
            namespace: member.metadata.namespace.as_deref(),
            name: &member.name_any(),
            uid: member.metadata.uid.as_deref(),
            resource_version: member.metadata.resource_version.as_deref(),
            terminating: member.metadata.deletion_timestamp.is_some(),
            sole_owner,
        },
        claim,
    )
}

// Rule — Admit only the named live member in the retained namespace with an exact sole Claim controller and both nonempty fence fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == claim_member_matches_rule(observed, claim)))]
pub fn claim_member_matches(
    observed: ObservedClaimMember<'_>,
    claim: ClaimMemberIdentity<'_>,
) -> bool {
    let name = match claim.member_name {
        Some(name) => name,
        None => "",
    };
    let (Some(uid), Some(version), Some(owner)) =
        (observed.uid, observed.resource_version, observed.sole_owner)
    else {
        return false;
    };
    observed.namespace == Some(claim.namespace)
        && observed.name == name
        && !uid.is_empty()
        && !version.is_empty()
        && !observed.terminating
        && owner.controller == Some(true)
        && owner.api_version == NATIVE_POOL_API_VERSION
        && owner.kind == "SandboxClaim"
        && owner.name == claim.claim_name
        && owner.uid == claim.claim_uid
}
