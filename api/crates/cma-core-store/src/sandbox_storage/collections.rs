//! Ordered collection initialization inventory for the shared Sandbox Mongo store.

use crate::core_store::{
    AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS, SANDBOXES, SANDBOX_EVENTS, SANDBOX_SESSIONS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("collections_spec.rs");

/// Names still supplied by the application and its owning crates.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupCollectionNames {
    pub settings: &'static str,
    pub budget: &'static str,
    pub schema_floor: &'static str,
    pub credential_issuance: &'static str,
    pub workspaces: &'static str,
    pub worktrees: &'static str,
    pub access_tools: &'static str,
    pub access_requests: &'static str,
    pub reuse_bindings: &'static str,
    pub first_messages: &'static str,
    pub agent_log: &'static str,
    pub agent_artifacts: &'static str,
    pub media_uploads: &'static str,
    pub sandbox_controls: &'static str,
    pub resource_policies: &'static str,
    pub resource_shares: &'static str,
    pub share_commands: &'static str,
    pub usage_states: &'static str,
    pub usage_events: &'static str,
    pub sandbox_billing: &'static str,
    pub sandbox_admissions: &'static str,
    pub checkpoints: &'static str,
    pub warm_sandboxes: &'static str,
    pub native_prepared: &'static str,
}

/// Rule — Keep the original collection names in startup order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_startup_collections_rule(names, result)))]
pub const fn sandbox_startup_collections(names: &StartupCollectionNames) -> [&'static str; 34] {
    [
        names.settings,
        names.budget,
        SANDBOX_SESSIONS,
        "sandbox_retained_availability",
        SANDBOXES,
        names.schema_floor,
        names.credential_issuance,
        names.workspaces,
        names.worktrees,
        AGENTS,
        names.access_tools,
        names.access_requests,
        names.reuse_bindings,
        names.first_messages,
        names.agent_log,
        "agent_suggestions",
        "agent_channel_usage",
        "channel_usage_events",
        AGENT_COMMANDS,
        names.agent_artifacts,
        names.media_uploads,
        names.sandbox_controls,
        AGENT_COMMAND_ORDERS,
        names.resource_policies,
        names.resource_shares,
        names.share_commands,
        SANDBOX_EVENTS,
        names.usage_states,
        names.usage_events,
        names.sandbox_billing,
        names.sandbox_admissions,
        names.checkpoints,
        names.warm_sandboxes,
        names.native_prepared,
    ]
}
