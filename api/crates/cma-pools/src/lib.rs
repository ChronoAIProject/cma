//! Domain rules for warm pools and released runtime lanes.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod canary_key;
mod prepared_pass;
mod proof_annotations;
pub mod released_runtime;
mod runtime_image;
pub mod runtime_pointer;
pub mod selection;
pub mod warm_pool;

pub use prepared_pass::{merge_cause, PreparedPassCause};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
