//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod native_retry;
mod retry;
mod scheduling;

pub use native_retry::{native_retry_layer, NativeRetry, SingleCreateDispatch};
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
