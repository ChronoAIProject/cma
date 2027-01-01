pub(super) use cma_sandbox_adapter::runtime_decode::{decode, Error};

#[cfg(test)]
#[path = "runtime_decode_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "runtime_decode_allocation_tests.rs"]
mod allocation_tests;
