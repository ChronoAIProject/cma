pub(super) use crate::runtime_decode::{decode, Error};

#[cfg(test)]
#[path = "runtime_decode_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "runtime_decode_allocation_tests.rs"]
mod allocation_tests;
