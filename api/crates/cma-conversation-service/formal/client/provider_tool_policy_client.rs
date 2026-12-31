use cma_conversation_service::provider_tool_policy::{
    provider_tool_capability, provider_tool_setup, provider_tool_target,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

pub fn check_provider_tool_capability(value: &str) {
    let result = provider_tool_capability(value);
    assert(match result { Some(capability) => capability.spec_bytes() == value.spec_bytes().skip(7), None => true }); // checks provider_tool_capability_rule with check_provider_tool_capability in provider_tool_capability_borrows_the_exact_utf8_suffix
    proof {
        reveal_strlit("Bearer ");
        reveal_strlit("bearer ");
        assert(vstd::utf8::encode_utf8("Bearer "@).len() == 7) by (compute);
        assert(vstd::utf8::encode_utf8("bearer "@).len() == 7) by (compute);
    }
    let missing = provider_tool_capability("Bearer ");
    assert(missing.is_none());
    let wrong_scheme = provider_tool_capability("bearer ");
    assert(wrong_scheme.is_none());
}

}
