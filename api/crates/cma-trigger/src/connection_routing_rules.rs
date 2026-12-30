//! Routing rules for hosted subscription and integration requests.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_routing_rules_spec.rs");

// Rule — The hosted subscription route requires the exact configured ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_route_result(service,subscription,result)))]
pub fn is_subscription_connection(service: &str, subscription: &str) -> bool {
    service == subscription
}

// Rule — Without a provider, only a request with no integrations can proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_requirements_route_result(provider,integration_count,result)))]
pub fn connection_requirements_allowed(provider: bool, integration_count: usize) -> bool {
    provider || integration_count == 0
}

// Rule — Requirements follow the first request position for each service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_request_position_result(service,requested,result)))]
pub fn connection_request_position(service: &str, requested: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= requested.len(),
        forall|i:int| 0 <= i < index ==> (#[trigger] requested@[i])@ != service@,
        decreases requested.len() - index,
    ))]
    while index < requested.len() {
        if requested[index] == service {
            return Some(index);
        }
        index += 1;
    }
    None
}
