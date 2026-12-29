//! Agent Manager resource management and its HTTP request boundary.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod activity_request;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod cached_document;
#[doc(hidden)]
pub mod creation_key;
mod entity_tag;
mod http_problem;
#[doc(hidden)]
pub mod model_lineage;
mod request_rules;
#[doc(hidden)]
pub mod reservation;
#[doc(hidden)]
pub mod runtime_update;
#[doc(hidden)]
pub mod transfer_charge;

#[doc(hidden)]
pub use activity_request::*;
pub use entity_tag::*;
pub use http_problem::*;
pub use request_rules::*;

// Integration tests link the product build. Layer 1 owns the legacy mixed-protocol
// unit suite because it composes both sides of that boundary.

#[cfg(not(any(test, verus_keep_ghost)))]
pub mod agent_page;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod auth;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod conversation;
#[cfg(not(any(test, verus_keep_ghost)))]
#[path = "rest/desktop_telemetry.rs"]
pub mod desktop_telemetry;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod durable_recovery;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod model_budget_problem;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod model_funding_problem;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod request_custody;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod resource_auth;
#[cfg(not(any(test, verus_keep_ghost)))]
mod response_binding;
#[cfg(not(any(test, verus_keep_ghost)))]
pub use response_binding::ResponseBinding;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod rest;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod stream_telemetry;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod tickets;
#[cfg(not(any(test, verus_keep_ghost)))]
pub use auth::{AuthMethod, AuthenticatedCaller, AuthenticatedSubject, DelegatedCredential};
#[cfg(not(any(test, verus_keep_ghost)))]
pub use conversation::AgentConversationState;
#[cfg(not(any(test, verus_keep_ghost)))]
pub use resource_auth::AuthenticatedResourceCaller;
#[cfg(not(any(test, verus_keep_ghost)))]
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

#[cfg(not(any(test, verus_keep_ghost)))]
mod shared_request;
#[cfg(not(any(test, verus_keep_ghost)))]
pub use shared_request::{previous_conflict, request_preferences, tool_exit_codes};
