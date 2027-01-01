//! Bind the moved memory implementation to the original Hosted runtime interface.
crate::hosted_memory_authority_binding!();

#[cfg(test)]
#[path = "memory_authority_tests.rs"]
mod tests;
