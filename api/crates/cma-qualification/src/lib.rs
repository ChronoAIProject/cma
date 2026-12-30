//! Local qualification controls and their portable observation contract.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod evidence_rules;
pub mod failpoint;
pub mod lease_contract;
pub mod lifecycle_evidence;

#[cfg(feature = "controls")]
mod registry;
#[cfg(feature = "controls")]
pub mod scope;
#[cfg(all(unix, feature = "controls"))]
pub use registry::transport;
#[cfg(feature = "controls")]
pub use registry::{
    ArmError, ArmedControl, ReachedControl, Registry, RenewalArm, RenewalEvidence, RenewalOutcome,
    RevokeArm, RevokeCase,
};

#[cfg(feature = "controls")]
pub mod warm_pool;
