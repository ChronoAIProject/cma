//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod create;
mod create_readiness;
pub mod receiver_renewal;
pub mod released_runtime;
mod retry;
mod scheduling;

pub use create::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};
pub use create_readiness::running_member_ready_pending;
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
