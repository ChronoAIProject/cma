use cma_trigger::connection_routing_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_subscription_route(service: &str, hosted: &str) {
    assert("codex-extra"@ != "codex"@) by(compute);
    let refused = is_subscription_connection("codex-extra", "codex");
    assert(!refused); // checks subscription_route_result with check_subscription_route in routed_handoffs_use_the_exact_hosted_id_and_keep_the_owner_and_link
    let exact = is_subscription_connection(service, hosted);
    assert(service@ == hosted@ ==> exact);
}

pub fn check_connection_requirements_route() {
    let refused = connection_requirements_allowed(false, 1);
    assert(!refused); // checks connection_requirements_route_result with check_connection_requirements_route in routed_requirements_stop_on_provider_refusal_and_restore_request_order
    let trusted_subscription_only = connection_requirements_allowed(false, 0);
    assert(trusted_subscription_only);
    let provider_integration = connection_requirements_allowed(true, 1);
    assert(provider_integration);
}

pub fn check_connection_request_position(service: &str) {
    let requested = [service, service];
    assert(requested@[0] == service && requested@[1] == service);
    let first = connection_request_position(service, &requested);
    assert(first == Some(0)); // checks connection_request_position_result with check_connection_request_position in routed_requirements_stop_on_provider_refusal_and_restore_request_order
    let absent = connection_request_position(service, &[]);
    assert(absent is None);
}
}
