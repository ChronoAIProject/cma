//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod fenced_delete;
pub mod kube_requests;
mod native_retry;
mod retry;
mod scheduling;

pub use fenced_delete::{fenced_delete_params, DeleteFenceRefusal};
pub use native_retry::{native_retry_layer, NativeRetry, SingleCreateDispatch};
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
