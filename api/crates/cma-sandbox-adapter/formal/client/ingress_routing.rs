use cma_sandbox_adapter::runtime_routing_backend_ingress::admitted_runtime_route;
use vstd::prelude::*;

verus! {

pub fn check_admitted_runtime_route(owned: bool, handle: &[u8]) {
    let result = admitted_runtime_route(owned, handle);
    assert({ // checks admitted_runtime_route_rule with check_admitted_runtime_route in ingress_routing::recorded_provider_requires_ownership_and_exact_prefix
        &&& (result is ForeignOwnership) == !owned
        &&& (result is AgentSandbox) == (owned && handle@.len() >= 14
            && handle@.take(14) =~= b"agent-sandbox:"@)
        &&& (result is OpenSandbox) == (owned && (handle@.len() < 14
            || !(handle@.take(14) =~= b"agent-sandbox:"@)))
    });
    let prefix: &[u8] = b"agent-sandbox:";
    let exact = admitted_runtime_route(true, prefix);
    let embedded_handle: &[u8] = b"xagent-sandbox:";
    let embedded = admitted_runtime_route(true, embedded_handle);
    let foreign = admitted_runtime_route(false, b"agent-sandbox:fixture");
    assert(prefix@ =~= b"agent-sandbox:"@);
    assert(exact is AgentSandbox);
    assert(embedded_handle@[0] != b"agent-sandbox:"@[0]);
    assert(embedded is OpenSandbox);
    assert(foreign is ForeignOwnership);
}

}
