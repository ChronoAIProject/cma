//! Account erasure route classification and session entitlement reporting.

use cma_types::{Capability, SubjectId};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("standing_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StandingGate {
    RequiresOwnerSession,
    Allow,
    Read,
    Write,
}

// Rule — These status and sign-out paths stay available during account erasure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == erasure_exception(method, path)))]
pub fn allowed_while_erasing(method: &str, path: &str) -> bool {
    (method == "GET" && (path == "/auth/session" || path == "/api/v1/account/deletion"))
        || ((method == "GET" || method == "POST") && path == "/auth/logout")
}

// Rule — Require the owner for deletion routes before considering erasure exceptions and standing reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_gate_rule(method, path, owner, result)))]
pub fn standing_gate(method: &str, path: &str, owner: bool) -> StandingGate {
    if path == "/api/v1/account/deletion" && (method == "GET" || method == "POST") && !owner {
        return StandingGate::RequiresOwnerSession;
    }
    if allowed_while_erasing(method, path)
        || (method == "POST" && path == "/api/v1/account/deletion" && owner)
    {
        return StandingGate::Allow;
    }
    if method == "GET" || method == "HEAD" {
        StandingGate::Read
    } else {
        StandingGate::Write
    }
}

// Rule — Report the account-deletion entitlement only for the same verified owner when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_entitlement_rule(caller, authority, enabled, result)))]
pub fn includes_delete_own_account(
    caller: &SubjectId,
    authority: Option<&SubjectId>,
    enabled: bool,
) -> bool {
    enabled
        && match authority {
            Some(owner) => caller.as_str() == owner.as_str(),
            None => false,
        }
}

// Rule — Every capability carries its published session entitlement name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ =~= entitlement_name(capability)@))]
pub fn wire_name(capability: Capability) -> &'static str {
    match capability {
        Capability::CreateSandbox => "create_sandbox",
        Capability::UseOwnSandboxes => "use_own_sandboxes",
        Capability::DeleteOwnSandbox => "delete_own_sandbox",
        Capability::ManageOwnBots => "manage_own_bots",
        Capability::ManageOwnProfiles => "manage_own_profiles",
        Capability::PublishTriggers => "publish_triggers",
        Capability::LaunchTriggers => "launch_triggers",
        Capability::ReadAllSandboxes => "read_all_sandboxes",
        Capability::ControlAnySandbox => "control_any_sandbox",
        Capability::ReadRuntimeInventory => "read_runtime_inventory",
        Capability::ReadEventLog => "read_event_log",
        Capability::ReadActivityLog => "read_activity_log",
        Capability::ReadUserDirectory => "read_user_directory",
        Capability::ConfigurePlatform => "configure_platform",
        Capability::UseBindingConversations => "use_binding_conversations",
        Capability::ManageProviderBindings => "manage_provider_bindings",
        Capability::ManageGatewayRecords => "manage_gateway_records",
    }
}

// Rule — Responses command admission applies only to POST on a supported matched route template.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_command_route(method, matched)))]
pub fn is_response_command_route(method: &str, matched: Option<&str>) -> bool {
    let Some(path) = matched else { return false };
    method == "POST"
        && (path == "/api/v2/responses"
            || path == "/api/v2/agents/{agent_id}/responses"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/send-now")
}

// Rule — Direct Agent commands apply only to POST on one of the matched input or control templates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agent_command_route(method, matched)))]
pub fn is_agent_command_admission_route(method: &str, matched: Option<&str>) -> bool {
    let Some(path) = matched else { return false };
    method == "POST"
        && (path == "/api/v1/agents/{id}/input"
            || path == "/api/v1/agents/{id}/steer"
            || path == "/api/v1/agents/{id}/interrupt"
            || path == "/api/v1/agents/{id}/approvals/{request_id}")
}

// Rule — Defer the opening standing read only for an enabled, keyed, unbound own-Sandbox deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_deferral_rule(enabled, method, route, unbound, authorized, key, result)))]
pub fn defer_sandbox_delete(
    enabled: bool,
    method: &str,
    route: Option<&str>,
    unbound: bool,
    authorized: bool,
    key: bool,
) -> bool {
    enabled
        && method == "DELETE"
        && match route {
            Some(path) => path == "/api/v1/sandboxes/{id}",
            None => false,
        }
        && unbound
        && authorized
        && key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DirectCommandDeferral<'a> {
    pub enabled: bool,
    pub method: &'a str,
    pub route: Option<&'a str>,
    pub unbound: bool,
    pub can_use_sandboxes: bool,
    pub independent: bool,
}

impl DirectCommandDeferral<'_> {
    // Rule — Check the prerequisites before inspecting the delegated command credential.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == may_check_direct_command(self)))]
    pub fn eligible(&self) -> bool {
        self.enabled
            && is_agent_command_admission_route(self.method, self.route)
            && self.unbound
            && self.can_use_sandboxes
            && self.independent
    }

    // Rule — Eligible Agent commands also require a usable command credential and a valid idempotency key.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_command_deferral_rule(self, command_authority, key, result)))]
    pub fn complete(&self, command_authority: bool, key: bool) -> bool {
        self.eligible() && command_authority && key
    }
}
