//! Bind the moved source to its original caller types.
cma_sandbox_adapter::hosted_runtime_routing_binding!();

#[path = "runtime_routing_provider_binding.rs"]
mod provider;
#[path = "runtime_routing_selection_binding.rs"]
mod selection;
#[cfg(test)]
#[path = "runtime_routing_backend_ingress_tests.rs"]
mod ingress_tests;
#[path = "retained_startup_policy_routing_binding.rs"]
mod retained_policy;
