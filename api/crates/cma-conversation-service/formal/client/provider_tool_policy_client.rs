use cma_conversation_service::provider_tool_policy::{provider_tool_setup, provider_tool_target};
use vstd::prelude::*;

verus! {

pub fn check_provider_tool_target(query: bool, scheme: bool, authority: bool, encoding: bool) {
    let admitted = provider_tool_target(query, scheme, authority, encoding);
    assert(admitted ==> !authority); // checks provider_tool_target_rule with check_provider_tool_target in provider_tool_relay_admits_only_the_original_requests
    assert(admitted ==> !query && !scheme && !encoding);
    let relative = provider_tool_target(false, false, false, false);
    let absolute_authority = provider_tool_target(false, false, true, false);
    assert(relative);
    assert(!absolute_authority);
}

pub fn check_provider_tool_setup() {
    let unsupported = provider_tool_setup("1.0", "tools/call");
    assert(unsupported.is_none()); // checks provider_tool_setup_rule with check_provider_tool_setup in provider_tool_relay_admits_only_the_original_requests
    let initialize = provider_tool_setup("2.0", "initialize");
    let ping = provider_tool_setup("2.0", "ping");
    let list = provider_tool_setup("2.0", "tools/list");
    let notification = provider_tool_setup("2.0", "notifications/initialized");
    let call = provider_tool_setup("2.0", "tools/call");
    let unknown = provider_tool_setup("2.0", "tools/unknown");
    assert(initialize == Some(true));
    assert(ping == Some(true));
    assert(list == Some(true));
    assert(notification == Some(true));
    assert(call == Some(false));
    assert(unknown.is_none());
}

}
