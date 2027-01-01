mod audit;
mod context;
mod identity;
mod policy;
mod share;
mod share_command;
mod share_links;
mod sharing_service;
mod store;

pub use audit::{
    ResourceAuthorityObservation, ResourceAuthorizationBasis, ResourceGrantObservation,
};
pub use context::{
    delegated_grant_input, CredentialContext, CredentialSource, MembershipError, OrganizationRole,
    MAX_MEMBERSHIP_AGE,
};
pub use identity::{ResourceActor, ResourceOwner};
pub use policy::{AccessError, AccessPurpose, ResourceCapability, ResourceScope};
pub use share::{ResourceSelector, ResourceShare, ShareMode, SharingIsolation};
pub use share_command::MAX_ACTIVE_RESOURCE_SHARES;
pub use share_links::{digest_valid, AgentShareAudience, AgentShareLink};
pub use store::ResourceTarget;

#[cfg(verus_keep_ghost)]
include!("access_spec.rs");

mod interaction;
mod recipients;
