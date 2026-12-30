pub type SandboxSupersededHome = cma_sandbox_domain::home_restore_records::SandboxSupersededHome<
    layer3_adapter::agent_sandbox::NativePoolClaimRequest,
>;
pub use cma_sandbox_domain::home_restore_records::{SandboxHomeRestore, SandboxHomeRestoreAttestation, SandboxHomeRestoreEvidence, SandboxHomeRestoreEvidenceKind, SandboxHomeRestoreReceipt};
#[cfg(test)]
use super::SandboxModelError;

#[cfg(test)]
#[path = "home_restore_tests.rs"]
mod tests;
