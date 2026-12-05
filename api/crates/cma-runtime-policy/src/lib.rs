//! Versioned policy values and immutable snapshots shared by runtime consumers.

mod registry;
mod snapshot;
mod state;

pub use registry::{
    ContractError, FailurePolicy, RegistryV1, RuntimeSwitchKey, Scope, SwitchSpec, SwitchValues,
};
pub use snapshot::{Freshness, Projection, Revision, SnapshotVersion, ValidatedSnapshot};
pub use state::{InstallResult, OperationPolicy, RuntimePolicyReader, SnapshotCell, SourceMode};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod retired_tests;
