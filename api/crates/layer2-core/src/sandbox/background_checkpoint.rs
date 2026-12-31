use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

#[cfg(test)]
use super::{RuntimeBinding, Sandbox, SandboxCheckpointRef, SandboxModelError, SandboxStatus};
pub type SandboxBackgroundCheckpointPlan =
    cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpointPlan<
        NativePoolClaimRequest,
    >;
pub type SandboxBackgroundCheckpoint =
    cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpoint<
        NativePoolClaimRequest,
    >;
pub use cma_sandbox_domain::background_checkpoint_records::SandboxBackgroundCheckpointProgress;

#[cfg(test)]
#[path = "background_checkpoint_tests.rs"]
mod tests;
