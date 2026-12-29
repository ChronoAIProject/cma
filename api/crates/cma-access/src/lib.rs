//! Authorization policy and read-only access workflows for Sandbox resources.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod account_standing;
pub mod audit;
mod authority;
pub mod binding;
mod context;
pub mod deferred_standing;
pub mod inventory_memberships;
pub mod observation;
mod policy;
pub mod preflight;
pub mod release;
pub mod requests;
pub mod revocations;
mod rules;
#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use authority::{OrganizationAuthority, OrganizationChoice};
pub use context::{CallerContext, OrganizationMembership};
pub use policy::AccessDecision;

use cma_types::resource_access::{
    CredentialSource, ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationBasis,
    ResourceGrantObservation,
};

/// The owner or an explicitly accepted, current ViewWrite link may mutate the
/// Agent home. A stale share observation cannot provide this authority.
// formal: core — Accept owner or active link authority. home_link and has_share_evidence prove the retained link gate over the share list. | rules::home_edit
pub fn require_home_mutation(
    decision: &AccessDecision,
    shares: &[cma_types::resource_access::ResourceShare],
    subject: &cma_types::SubjectId,
) -> Result<(), cma_types::resource_access::AccessError> {
    use cma_types::resource_access::{AccessError, ResourceCapability, ShareMode};
    let owner = decision.allows(ResourceCapability::ManageSharing);
    let linked_write = rules::has_share_evidence(shares.len(), |index| {
        let share = &shares[index];
        let view_write = share.mode == ShareMode::ViewWrite;
        let live = share.revoked_at.is_none();
        let retained_revision = view_write
            && live
            && decision
                .share_revisions
                .contains(&(share.id.clone(), share.revision));
        rules::home_link(
            view_write,
            live,
            retained_revision,
            retained_revision
                && share
                    .link
                    .as_ref()
                    .is_some_and(|link| link.accepted_subjects.contains(subject)),
        )
    });
    if rules::home_edit(owner, linked_write) {
        Ok(())
    } else {
        Err(AccessError::Forbidden)
    }
}
