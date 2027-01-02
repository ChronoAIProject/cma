//! Authorization policy and read-only access workflows for Sandbox resources.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod account_standing;
pub mod agent_tool_authority;
pub mod artifact_store;
pub mod audit;
mod authority;
pub mod binding;
mod context;
pub mod credit_interrupt;
pub mod deferred_standing;
pub mod execution_erasure;
pub mod execution_records;
pub mod guild_launch;
pub mod inventory_memberships;
pub mod inventory_rules;
pub mod observation;
pub mod observed_share;
mod policy;
pub mod preflight;
pub mod release;
pub mod revocation_status_rules;
pub mod revocation_store;
pub mod revocations;
pub mod startup_credential;
mod rules;
pub mod share_mutation;
pub mod startup_authority;
pub mod store_discovery;
pub mod store_inventory;
pub mod store_records;
pub mod store_snapshot;
#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use authority::{OrganizationAuthority, OrganizationChoice};
pub use context::{CallerContext, OrganizationMembership};
pub use policy::AccessDecision;

use cma_types::resource_access::{
    ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationBasis,
};

/// The owner or an explicitly accepted, current ViewWrite link may mutate the
/// Agent home. A stale share observation cannot provide this authority.
// formal: core — Accept owner or active link authority. home_link and has_share_evidence prove the retained link gate over the share list. | rules::home_edit
pub fn require_home_mutation(
    decision: &AccessDecision,
    shares: &[cma_types::resource_access::ResourceShare],
    subject: &cma_types::SubjectId,
) -> Result<(), cma_types::resource_access::AccessError> {
    let owner = decision.allows(rules::home_owner_capability());
    let linked_write = rules::has_share_evidence(shares.len(), |index| {
        let share = &shares[index];
        rules::home_link(
            share.mode,
            share.revoked_at.is_none(),
            rules::retains_share_revision(&decision.share_revisions, &share.id, share.revision),
            rules::accepted_home_subject(
                share
                    .link
                    .as_ref()
                    .map(|link| link.accepted_subjects.as_slice()),
                subject,
            ),
        )
    });
    rules::home_edit(owner, linked_write)
}

pub mod agent_tool_admission;

pub mod startup_tool_fence;
