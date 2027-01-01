//! Bind the moved memory implementation to the original Hosted runtime interface.
cma_sandbox_adapter::hosted_memory_process_binding!();

#[cfg(test)]
#[path = "memory_process_attachment_tests.rs"]
mod attachment_tests;
