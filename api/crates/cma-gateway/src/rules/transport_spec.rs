verus! {

pub open spec fn retained_key_generation(generation: u64, current: u64, result: bool) -> bool {
    result == (1 <= generation as int <= current as int)
}

pub open spec fn key_role_rule(label: &str, result: Option<KeyRole>) -> bool {
    match result {
        Some(KeyRole::Agent) => label@ == "agent"@,
        Some(KeyRole::Route) => label@ == "route"@,
        None => label@ != "agent"@ && label@ != "route"@,
    }
}

pub open spec fn callback_readback_rule(
    requested_key: &str, requested_url: &str, seen_key: &str, seen_url: Option<&str>, result: bool,
) -> bool {
    let observed = match seen_url { Some(url) => Some((seen_key@, url@)), None => None };
    result == (observed == Some((requested_key@, requested_url@)))
}

pub open spec fn connection_response_rule(status: u16, protocol: bool, result: ConnectionResponse) -> bool {
    let authorization_refused = set![401u16, 403u16].contains(status);
    let invalid_success = status / 100 == 2 && !protocol;
    &&& (result is Forbidden) == authorization_refused
    &&& (result is Missing) == (status == 404)
    &&& (result is Unsupported) == invalid_success
    &&& (result is Empty) == (status == 204 && protocol)
    &&& (result is Conflict) == (status == 409)
}

pub open spec fn gateway_protocol_header_rule(value: Option<&[u8]>, result: bool) -> bool {
    result == match value {
        Some(bytes) => bytes@ =~= seq![b'1'],
        None => false,
    }
}

pub open spec fn key_custody_rule(policy: KeyPolicy, result: bool) -> bool {
    let needs_route_constraints = (policy.role is Route) ==> (
        policy.services == 0 && policy.nodes == 0 && match policy.platform {
            Some(tag) => tag@ == "generic"@,
            None => false,
        });
    let excessive = policy.all_services || policy.all_nodes || policy.auto_connected_services
        || policy.scheduled_write || policy.bindings != 0;
    let authorized = policy.owner_matches && policy.scope@ == "proxy read"@
        && policy.purpose@ == "general"@ && policy.exact_node_ids;
    result == (authorized && !excessive && needs_route_constraints)
}

pub open spec fn provider_bot_rule(expected_bot: &str, expected_owner: &str, seen_bot: &str, seen_owner: &str, active: bool, platform: &str, result: bool) -> bool {
    result == !(expected_bot@ != seen_bot@ || expected_owner@ != seen_owner@ || !active
        || (platform@ != "telegram"@ && platform@ != "telegram-new"@))
}

pub open spec fn exact_route_rule(expected_bot: &str, seen_bot: Option<&str>, platform: &str, uses_held_key: bool, conversation: &str, default_agent: bool, result: bool) -> bool {
    let identified = match seen_bot { Some(id) => id@ == expected_bot@, None => false };
    let default_route = conversation@ == "*"@ && default_agent;
    result == (identified && uses_held_key && default_route
        && (platform@ == "telegram"@ || platform@ == "telegram-new"@))
}

pub open spec fn inventory_rule(total: u64, count: usize, result: bool) -> bool {
    result == (count as int == total as int && count <= 1_000)
}

pub open spec fn connection_inventory_budget_rule(seen: usize, incoming: usize, result: bool) -> bool {
    result == (seen as int + incoming as int <= 1_000)
}

pub open spec fn decimal_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> b'0' <= #[trigger] bytes[i] <= b'9'
}

pub open spec fn fraction_end(bytes: Seq<u8>, end: int) -> bool {
    end == bytes.len() || (0 <= end < bytes.len() && !(b'0' <= bytes[end] <= b'9'))
}

pub open spec fn expires_at_fraction_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == !(exists |i: int| 0 <= i < bytes.len() && decimal_prefix(bytes, i)
        && b'0' < bytes[i] <= b'9')
}

}
