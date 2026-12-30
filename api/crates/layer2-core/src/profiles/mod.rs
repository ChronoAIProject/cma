//! Profile compatibility paths and core-owned profile orchestration.

mod authoring_bridge;

pub mod authoring {
    pub use super::authoring_bridge::*;
}
mod owned_creation;

pub use cma_platform::profiles::*;
pub use owned_creation::{
    private_agent_profile_id, private_sandbox_profile_id, private_workspace_profile_id,
    PrivateProfileCreationService, PrivateSandboxProfileInput, ProfileCreationError,
};

#[cfg(any(test, feature = "test-support"))]
pub mod initial_publication_contract;
