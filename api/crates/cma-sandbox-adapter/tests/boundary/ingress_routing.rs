use cma_sandbox_adapter::runtime_routing_backend_ingress::{
    admitted_runtime_route, AdmittedRuntimeRoute,
};

#[test]
fn recorded_provider_requires_ownership_and_exact_prefix() {
    use AdmittedRuntimeRoute::{AgentSandbox, ForeignOwnership, OpenSandbox};
    for (handle, expected) in [
        ("agent-sandbox:", AgentSandbox),
        ("agent-sandbox:recorded", AgentSandbox),
        ("agent-sandbox:é", AgentSandbox),
        ("agent-sandbox", OpenSandbox),
        ("Agent-sandbox:recorded", OpenSandbox),
        ("xagent-sandbox:recorded", OpenSandbox),
        ("", OpenSandbox),
    ] {
        assert_eq!(admitted_runtime_route(true, handle.as_bytes()), expected);
        assert_eq!(
            admitted_runtime_route(false, handle.as_bytes()),
            ForeignOwnership
        );
    }
}
