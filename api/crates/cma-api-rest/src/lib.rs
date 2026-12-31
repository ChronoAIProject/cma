//! Agent Manager resource management and its HTTP request boundary.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod activity_request;
#[doc(hidden)]
pub mod admin_access_rules;
#[doc(hidden)]
pub mod admin_money_failure_rules;
#[doc(hidden)]
pub mod admin_permission_rules;
#[doc(hidden)]
pub mod agent_access_approval;
#[doc(hidden)]
pub mod agent_admission_rules;
#[doc(hidden)]
pub mod agent_artifact_rules;
#[doc(hidden)]
pub mod agent_file_rules;
#[doc(hidden)]
pub mod agent_profile_rules;
#[doc(hidden)]
pub mod agent_share_link_rules;
#[doc(hidden)]
pub mod answer_deliverable_rules;
#[doc(hidden)]
pub mod attachment_upload_rules;
#[doc(hidden)]
pub mod audit_filter_rules;
#[doc(hidden)]
pub mod binding_route_rules;
#[doc(hidden)]
pub mod browser_diagnostics_rules;
#[doc(hidden)]
pub mod marketplace_profile_rules;
#[doc(hidden)]
pub mod sandbox_profile_rules;
pub mod cached_document;
#[doc(hidden)]
pub mod creation_key;
#[doc(hidden)]
pub mod deletion_rules;
#[doc(hidden)]
pub mod document_read_rules;
mod entity_tag;
#[doc(hidden)]
pub mod export_package_rules;
#[doc(hidden)]
pub mod guild_permission_rules;
mod http_problem;
pub mod http_observation_rules;
pub use http_observation_rules::*;
#[doc(hidden)]
pub mod idempotency_guard;
#[doc(hidden)]
pub mod image_manager_retirement_rules;
#[doc(hidden)]
pub mod model_lineage;
mod money_codec;
#[doc(hidden)]
pub mod money_rules;
#[doc(hidden)]
pub mod operator_rules;
#[doc(hidden)]
pub mod openapi_cache_rules;
#[doc(hidden)]
pub mod preference;
pub use preference::{exact_prefer_field_matches, exact_prefer_member_matches, prefer_field_matches};
mod problem_response;
#[doc(hidden)]
pub mod identity_custody;
mod request_rules;
#[doc(hidden)]
pub mod reservation;
#[doc(hidden)]
pub mod sandbox_usage_rules;
#[doc(hidden)]
pub mod release_rules;
#[doc(hidden)]
pub mod revocation_read_rules;
#[doc(hidden)]
pub mod refusal_rules;
#[doc(hidden)]
pub mod runtime_update;
#[doc(hidden)]
pub mod transfer_charge;
#[doc(hidden)]
pub mod trigger_button_rules;
#[doc(hidden)]
pub mod trigger_publish_rules;

#[doc(hidden)]
pub use activity_request::*;
pub use entity_tag::*;
pub use http_problem::*;
pub use request_rules::*;

// Integration tests link the product build. Layer 1 owns the legacy mixed-protocol
// unit suite because it composes both sides of that boundary.

pub mod agent_page;
pub mod auth;
pub mod conversation;
#[path = "rest/desktop_telemetry.rs"]
pub mod desktop_telemetry;
pub mod durable_recovery;
pub mod model_budget_problem;
pub mod model_funding_problem;
pub mod request_custody;
pub mod resource_auth;
mod response_binding;
pub use response_binding::ResponseBinding;
pub mod rest;
pub mod stream_telemetry;
pub mod tickets;
pub use auth::{AuthMethod, AuthenticatedCaller, AuthenticatedSubject, DelegatedCredential};
pub use conversation::AgentConversationState;
pub use resource_auth::AuthenticatedResourceCaller;
pub use tickets::{
    AttachmentClaim, AttachmentTickets, IssuedTicket, MemoryTicketStore, RedeemedTicket,
    StoredTicket, TicketId, TicketStore,
};

/// A public-interface operation that remains available during the rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operation {
    Discover,
    /// Author, publish, share, and retire owned profiles.
    ManageProfiles,
    /// Search and read published profiles.
    ReadProfileMarketplace,
    /// Copy a published profile revision into an owned private draft.
    ForkMarketplaceProfile,
    /// Create, read, stop, and delete owned Agents.
    ManageAgents,
    /// Send a new message to an Agent.
    SendAgentInput,
    /// Replay one Agent's durable events.
    StreamAgentEvents,
    /// Resolve an Agent approval request.
    ResolveAgentApproval,
    /// Interrupt an Agent's active turn.
    InterruptAgent,
    /// Add steering input to an Agent's active turn.
    SteerAgent,
    /// Read an Agent's durable token usage.
    ReadAgentUsage,
    /// Read the resources attributed to an Agent's Sandbox.
    ReadAgentResources,
    /// Inspect and control deployment-wide resources.
    Administer,
    /// Create, list, inspect, and retire owned Sandboxes.
    ManageSandboxes,
    /// Create, list, inspect, and remove owned Workspaces.
    ManageWorkspaces,
    /// Inspect Worktrees attached to owned Workspaces.
    ReadWorktrees,
    /// Replay an owned Sandbox event stream.
    ReadSandboxEvents,
}

/// Protocol profiles declare only operations they currently implement.
pub trait InterfaceProfile {
    fn interface_id(&self) -> &'static str;
    fn operations(&self) -> &'static [Operation];
}

mod shared_request;
pub use shared_request::{previous_conflict, request_preferences, tool_exit_codes};
