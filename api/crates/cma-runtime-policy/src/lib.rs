//! Versioned policy values and immutable snapshots shared by runtime consumers.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

use std::sync::Mutex;

mod authority;
mod digest;
mod registry;
mod rules;
mod snapshot;
mod state;

#[cfg(verus_keep_ghost)]
include!("proof_exports_spec.rs");

pub use registry::{
    ContractError, FailurePolicy, RegistryV1, RuntimeSwitchKey, Scope, SwitchSpec, SwitchValues,
};
pub use snapshot::{Freshness, Projection, Revision, SnapshotVersion, ValidatedSnapshot};
pub use state::{InstallResult, OperationPolicy, RuntimePolicyReader, SnapshotCell, SourceMode};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod retired_tests;
