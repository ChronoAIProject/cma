//! Domain rules for warm pools and released runtime lanes.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod canary_key;
pub use warm_pool::lease::custody;
mod prepared_pass;
pub mod promotion_writes;
mod proof_annotations;
pub mod released_runtime;
mod released_snapshot;
mod runtime_image;
pub mod runtime_pointer;
pub mod selection;
pub mod warm_pool;

pub use prepared_pass::{merge_cause, PreparedPassCause};
pub use released_snapshot::{
    select_managed_agent_release, select_released_snapshot, ReleasedRuntimeChoice,
};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
