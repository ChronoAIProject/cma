//! Versioned policy values and immutable snapshots shared by runtime consumers.

mod default_profile;
mod environment;
mod registry;
mod snapshot;
mod state;
pub mod versioned;

pub use default_profile::{DefaultDecision, DefaultProfile, DefaultSource, EnvironmentDefaults};
pub use environment::{Environment, EnvironmentContext};
pub use registry::{
    ContractError, FailurePolicy, RegistryV1, RuntimeSwitchKey, Scope, SwitchSpec, SwitchValues,
};
pub use snapshot::{Freshness, Projection, Revision, SnapshotVersion, ValidatedSnapshot};
pub use state::{InstallResult, OperationPolicy, RuntimePolicyReader, SnapshotCell, SourceMode};

#[cfg(test)]
mod tests;
