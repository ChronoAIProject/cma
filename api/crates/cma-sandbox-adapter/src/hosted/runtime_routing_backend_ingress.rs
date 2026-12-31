#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_routing_backend_ingress_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmittedRuntimeRoute {
    ForeignOwnership,
    AgentSandbox,
    OpenSandbox,
}

// Rule — Refuse a foreign request before selecting the originally recorded provider.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_runtime_route_rule(owned, handle@, result)))]
pub fn admitted_runtime_route(owned: bool, handle: &[u8]) -> AdmittedRuntimeRoute {
    if !owned {
        return AdmittedRuntimeRoute::ForeignOwnership;
    }
    let prefix = b"agent-sandbox:";
    if handle.len() < prefix.len() {
        return AdmittedRuntimeRoute::OpenSandbox;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            owned,
            prefix@ == b"agent-sandbox:"@,
            prefix@.len() <= handle@.len(),
            index <= prefix@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] handle@[i]) == prefix@[i],
        decreases prefix@.len() - index,
    ))]
    while index < prefix.len() {
        if handle[index] != prefix[index] {
            return AdmittedRuntimeRoute::OpenSandbox;
        }
        index += 1;
    }
    AdmittedRuntimeRoute::AgentSandbox
}
