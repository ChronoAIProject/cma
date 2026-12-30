//! Versioned configuration for sandboxes, workspaces, and agents.

mod admin;
mod agent;
pub mod aggregate_mirrors;
pub mod authoring;
mod availability;
pub mod binding_revisions;
mod common;
mod connections;
pub mod default_metadata;
pub mod default_profiles;
mod digest;
pub mod document_encoding;
pub mod draft_admission;
pub mod draft_mutation;
pub mod draft_pins;
pub mod draft_save;
pub mod index_plan;
pub mod indexes;
pub mod keep_alive;
pub mod lookup;
mod marketplace;
mod marketplace_mutations;
pub mod marketplace_mongo_read;
pub mod marketplace_mongo_write;
mod marketplace_query;
mod marketplace_support;
mod marketplace_visibility;
pub mod mongo_documents;
pub mod mongo_marketplace;
pub mod mongo_operator;
pub mod mongo_profiles;
pub mod mongo_references;
pub mod mongo_store;
pub mod operator_inventory;
pub mod operator_retirement;
mod owned_creation;
pub mod owned_initial_read;
pub mod page_reads;
pub mod pin_admission;
pub mod pinned_agents;
mod public_values;
pub mod publication_write;
pub mod references;
pub mod retirement;
pub mod retry_pause;
pub mod revision_reads;
mod sandbox;
pub mod service_trust;
pub use crate::rules::valid_runtime_image;
pub use availability::SandboxProfileAvailability;
mod validation;
mod workspace;

pub mod store;
pub mod summaries;
pub mod summary_query;

pub use admin::{
    ProfileAdminQuery, ProfileAdminStore, ProfileAdminSummary, ProfileKind, ProfileLocator,
};
pub use agent::{
    AgentProfile, AgentProfileContent, AgentProfileRevision, AgentProfileSnapshot, PermissionLevel,
    SkillRef, SkillSource, ThinkingEffort,
};
pub use common::{
    AgentProfileRef, ProfileError, ProfileVisibility, SandboxProfileRef, WorkspaceProfileRef,
    MAX_PROFILE_NAME_BYTES,
};
pub use digest::content_digest;
pub use marketplace::{
    require_trust_confirmation, ForkedProfile, MarketplaceEntry, MarketplaceError, MarketplaceKind,
    MarketplaceLocator, MarketplacePage, MarketplaceQuery, MarketplaceRevision, MarketplaceService,
    MarketplaceStore, MarketplaceSummary, ResolvedProfileName, ResolvedProfileRevision,
    TrustConfirmation,
};
pub use owned_creation::{
    private_agent_profile_id, private_sandbox_profile_id, private_workspace_profile_id,
    PrivateProfileCreationService, PrivateSandboxProfileInput, ProfileCreationAuthority,
    ProfileCreationError, ProfileCreationStore,
};
#[doc(hidden)]
pub use public_values::PublicValueTestScanner;
pub use public_values::{PublicValueScanError, PublicValueScanner};
pub use sandbox::{
    AgentProvider, EnvironmentVariable, ModelAccess, ProfileCapacityBounds, SandboxProfile,
    SandboxProfileContent, SandboxProfileRevision, SandboxProfileSnapshot,
};
pub use store::{
    AgentProfileStore, InMemoryProfileStore, ProfilePage, ProfilePageRequest, ProfileStoreError,
    ProfileUseRecorder, SandboxProfileStore, WorkspaceProfileStore,
};
pub use validation::{validate_command, validate_workspace_name};
pub use workspace::{
    WorkspaceLocation, WorkspaceProfile, WorkspaceProfileContent, WorkspaceProfileRevision,
    WorkspaceProfileSnapshot,
};

#[cfg(test)]
mod public_value_policy_tests;
#[cfg(test)]
mod tests;
