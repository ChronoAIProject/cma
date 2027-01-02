//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod create;
pub mod hosted_mutation_authority;
pub mod hosted_observation;
pub mod pool_model_admission;
pub mod receiver_renewal;
pub mod released_runtime;
pub mod retained_native_identity;
pub mod retained_native_request;
mod retry;
mod scheduling;
pub mod template_network_admission;

pub use create::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
