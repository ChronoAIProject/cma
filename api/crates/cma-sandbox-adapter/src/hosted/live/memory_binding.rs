//! Bind the moved memory implementation to the original Hosted runtime interface.
cma_sandbox_adapter::hosted_memory_binding!();

#[path = "memory_state_binding.rs"]
mod state;
#[path = "memory_authority_binding.rs"]
mod authority;
#[path = "memory_bootstrap_binding.rs"]
mod bootstrap;
#[path = "memory_credential_requests_binding.rs"]
mod credential_requests;
#[path = "memory_home_binding.rs"]
mod home;
#[path = "memory_mutations_binding.rs"]
mod mutations;
#[path = "memory_observations_binding.rs"]
mod observations;
#[path = "memory_prepared_bootstrap_binding.rs"]
mod prepared_bootstrap;
#[path = "memory_probes_binding.rs"]
mod probes;
#[path = "memory_process_binding.rs"]
mod process;
#[path = "memory_workspace_binding.rs"]
mod workspace;
#[cfg(test)]
#[path = "checkpoint_transport_tests.rs"]
pub(super) mod lifecycle_tests;
