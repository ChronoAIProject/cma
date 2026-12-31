//! Resource policy separates retained ownership, authenticated authority and
//! actual attribution. Evidence is supplied by trusted adapters, never by DTOs
//! or historical command receipts. Legacy aggregates remain personally owned.

mod audit;
mod binding;
pub mod execution;
mod identity {
    pub use cma_types::resource_access::{ResourceActor, ResourceOwner};
}
mod inventory;
pub(crate) use cma_access::inventory_memberships::InventoryMemberships;
mod agent_projection;
mod personal;
mod personal_inventory;
pub mod revocations;
mod sandbox_inventory;
mod service;
mod share {
    pub use cma_types::resource_access::{
        ResourceSelector, ResourceShare, ShareMode, SharingIsolation,
    };
}
mod share_links;
pub use share_links::{AgentShareAudience, AgentShareLink, CreateAgentShareLink};
mod share_command;
mod sharing_service;
mod standing;
mod store;

pub use audit::{
    ResourceAuthorityObservation, ResourceAuthorizationAudit, ResourceAuthorizationBasis,
    ResourceGrantObservation,
};
pub use cma_access::{
    AccessDecision, CallerContext, OrganizationAuthority, OrganizationChoice,
    OrganizationMembership,
};
pub use cma_types::resource_access::{
    AccessError, AccessPurpose, CredentialContext, CredentialSource, MembershipError,
    OrganizationRole, ResourceCapability, ResourceScope, MAX_MEMBERSHIP_AGE,
};
pub use identity::{ResourceActor, ResourceOwner};
pub type ResourceLineage = cma_sandbox_domain::resource_access::lineage::ResourceLineage<
    layer3_adapter::agent_sandbox::NativePoolClaimRequest,
>;
pub use service::{AuthorizedResource, ResourceAccessError, ResourceAccessService};
pub use share::{ResourceSelector, ResourceShare, ShareMode, SharingIsolation};
pub use share_command::{
    plan_share_mutation, ResourceShareStore, ShareChange, ShareMutation, ShareMutationPlan,
    ShareMutationReceipt, MAX_ACTIVE_RESOURCE_SHARES,
};
pub use sharing_service::ShareCommand;
pub use store::{
    OrganizationOwnershipEvidence, PersonalAgentInventoryFence, PersonalAgentOrphanFence,
    PersonalSandboxFence, PersonalSandboxFenceRoot, ResourceAccessSnapshot, ResourceAccessStore,
    ResourceAccessStoreError, ResourcePolicyFence, ResourcePolicyRecord, ResourceTarget,
};

#[cfg(test)]
mod tests;
