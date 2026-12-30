//! Erase proof hints in ordinary Rust builds.

#[allow(unused_macros)]
macro_rules! proof {
    ($($tokens:tt)*) => {};
}

pub(crate) use proof;

#[allow(unused_macros)]
macro_rules! proof_decl {
    ($($tokens:tt)*) => {};
}

pub(crate) use proof_decl;
