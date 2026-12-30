verus! {

pub open spec fn erasure_exception(method: &str, path: &str) -> bool {
    (path@ =~= "/auth/logout"@ && (method@ =~= "GET"@ || method@ =~= "POST"@))
        || (method@ =~= "GET"@ && (path@ =~= "/auth/session"@ || path@ =~= "/api/v1/account/deletion"@))
}

pub open spec fn standing_gate_rule(method: &str, path: &str, owner: bool, result: StandingGate) -> bool {
    let read = method@ =~= "GET"@ || method@ =~= "HEAD"@;
    let deletion = path@ =~= "/api/v1/account/deletion"@
        && (method@ =~= "GET"@ || method@ =~= "POST"@);
    let refuses = deletion && !owner;
    let bypasses = !refuses && (deletion || erasure_exception(method, path));
    ((result is RequiresOwnerSession) == refuses)
        && ((result is Allow) == bypasses)
        && ((result is Read) == (!refuses && !bypasses && read))
        && ((result is Write) == (!refuses && !bypasses && !read))
}

pub open spec fn deletion_entitlement_rule(
    caller: &SubjectId,
    authority: Option<&SubjectId>,
    enabled: bool,
    result: bool,
) -> bool {
    result == (enabled && authority is Some && authority->Some_0.0@ =~= caller.0@)
}

pub open spec fn entitlement_name(capability: Capability) -> &'static str {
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


pub open spec fn response_command_route(method: &str, matched: Option<&str>) -> bool {
    let routes = seq![
        "/api/v2/responses"@, "/api/v2/agents/{agent_id}/responses"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/controls"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/send-now"@,
    ];
    method@ =~= "POST"@ && matched is Some && routes.contains(matched->Some_0@)
}

pub open spec fn agent_command_route(method: &str, matched: Option<&str>) -> bool {
    let routes = seq![
        "/api/v1/agents/{id}/input"@, "/api/v1/agents/{id}/steer"@,
        "/api/v1/agents/{id}/interrupt"@, "/api/v1/agents/{id}/approvals/{request_id}"@,
    ];
    method@ =~= "POST"@ && matched is Some && routes.contains(matched->Some_0@)
}

pub open spec fn sandbox_deferral_rule(
    enabled: bool, method: &str, route: Option<&str>, unbound: bool,
    authorized: bool, key: bool, result: bool,
) -> bool {
    result == (enabled && unbound && authorized && key && method@ =~= "DELETE"@
        && route is Some && route->Some_0@ =~= "/api/v1/sandboxes/{id}"@)
}

pub open spec fn may_check_direct_command(facts: &DirectCommandDeferral) -> bool {
    facts.enabled && facts.unbound && facts.can_use_sandboxes && facts.independent
        && agent_command_route(facts.method, facts.route)
}

pub open spec fn direct_command_deferral_rule(
    facts: &DirectCommandDeferral,
    command_authority: bool,
    key: bool,
    result: bool,
) -> bool {
    result == (may_check_direct_command(facts) && command_authority && key)
}

}
