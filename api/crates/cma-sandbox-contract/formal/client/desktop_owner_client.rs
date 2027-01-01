use cma_sandbox_contract::desktop_ownership::rules::{
    desktop_port_route, desktop_post_state, desktop_readiness_allowed, desktop_refusal_response,
    DesktopPortRoute, DesktopPostState,
};
use vstd::prelude::*;

verus! {

pub fn check_desktop_readiness() {
    let legacy = desktop_readiness_allowed(None);
    let exact = desktop_readiness_allowed(Some("boot"));
    let empty = desktop_readiness_allowed(Some(""));
    assert(legacy && !exact && !empty); // checks desktop_readiness_allowed_rule with desktop_owner_client::check_desktop_readiness in desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
}

pub fn check_desktop_port_route() {
    let actual = desktop_port_route(Some(17u64));
    let absent = desktop_port_route(None::<u64>);
    assert(actual == DesktopPortRoute::Owned(17u64) && absent is Fallback); // checks desktop_port_route_rule with desktop_owner_client::check_desktop_port_route in desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
}

pub fn check_desktop_post_state() {
    let idle = desktop_post_state(false, false);
    let pending = desktop_post_state(true, false);
    let reply = desktop_post_state(true, true);
    let early_reply = desktop_post_state(false, true);
    assert(idle is NotStarted && pending is Pending && reply is Response && early_reply is Response); // checks desktop_post_state_rule with desktop_owner_client::check_desktop_post_state in desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
}

pub fn check_desktop_refusal_response() {
    let unavailable = desktop_refusal_response(503);
    let adjacent = desktop_refusal_response(502);
    assert(unavailable && !adjacent); // checks desktop_refusal_response_rule with desktop_owner_client::check_desktop_refusal_response in desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
}

}
