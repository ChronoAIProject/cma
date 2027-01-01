//! Native v2 Sandbox Claim ownership and readback identity.

use kube::api::DynamicObject;

use super::v2_claim_ownership_policy::v2_has_foreign_claim_controller;

// formal: blocked — Present the entire original member owner list to the Claim ownership rule. | Kubernetes DynamicObject and owner references | Refuse a different nonempty controller Claim UID even when the original Claim also appears in the list. | native_v2_claim_ownership::member_owner_keeps_the_actual_claim_uid_and_reference_kind
pub fn member_has_foreign_claim_controller(member: &DynamicObject, original_uid: &str) -> bool {
    let owners: Vec<_> = member
        .metadata
        .owner_references
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|owner| {
            (
                owner.api_version.as_str(),
                owner.kind.as_str(),
                owner.uid.as_str(),
                owner.controller,
            )
        })
        .collect();
    v2_has_foreign_claim_controller(crate::NATIVE_POOL_API_VERSION, original_uid, &owners)
}
