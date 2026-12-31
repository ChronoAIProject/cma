//! Layer 3 exports of the process-wide capacity authority.
pub(crate) use cma_sandbox_adapter::capacity::RuntimePermit;
pub use cma_sandbox_adapter::capacity::{
    RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimeCapacityFailure, RuntimeCapacityReason,
    RuntimePermitKind, RuntimeWorkloadClass,
};
