//! Bind the moved memory implementation to the original Hosted runtime interface.
crate::hosted_memory_process_binding!();

#[cfg(test)]
#[path = "memory_process_attachment_tests.rs"]
mod attachment_tests;
