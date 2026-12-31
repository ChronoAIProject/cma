//! Domain rules for warm pools and released runtime lanes.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod abort_cleanup;
pub mod admin_view;
pub mod armed_wake;
pub mod canary_key;
pub use warm_pool::lease::custody;
pub mod legacy_drain;
pub mod mutation_permit_bridge;
pub mod prepare_reconcile;
pub mod prepared_completion;
pub mod prepared_plan_set;
pub mod prepared_ready_age;
mod prepared_pass;
pub mod promotion_writes;
pub use warm_pool::lease::provider_authority;
mod proof_annotations;
pub mod qualification_read;
pub mod release_step;
pub mod released_runtime;
mod runtime_image;
pub mod runtime_pointer;
pub mod runtime_pointer_source;
pub mod selection;
pub mod warm_pool;

pub use prepared_pass::{merge_cause, PreparedPassCause};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
