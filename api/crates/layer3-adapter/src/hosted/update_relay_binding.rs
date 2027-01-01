//! Bind the original scoped transport authority and ingress budget.
cma_sandbox_adapter::hosted_update_relay_binding!();

#[cfg(test)]
#[path = "update_relay_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "update_relay_ingress_tests.rs"]
mod ingress_tests;
