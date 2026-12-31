//! Runtime pointer integration at the registry and durable store boundaries.

mod controller;
pub(crate) mod operator;
mod registry;

use cma_pools::released_runtime::ReleasedLane;
use cma_pools::runtime_pointer_source::{
    PointerObservation, PointerUnavailable, RuntimePointerSource,
};

pub(crate) use controller::RuntimePointerController;
pub(crate) use registry::valid_digest;
pub(crate) use registry::{RegistryRuntimePointers, RuntimePointerConfig};
