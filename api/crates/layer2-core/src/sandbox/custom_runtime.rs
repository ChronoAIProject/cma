#[cfg(test)]
use super::{Sandbox, SandboxModelError};
use layer3_adapter::agent_sandbox::NativePoolClaimRequest;
pub type SandboxCustomRuntimeState =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeState<
        NativePoolClaimRequest,
    >;
pub type SandboxCustomRuntimeMigration =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeMigration<
        NativePoolClaimRequest,
    >;
pub type SandboxCustomRuntimeOrigin =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeOrigin<
        NativePoolClaimRequest,
    >;

#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod refusal_tests;
#[cfg(test)]
pub(in crate::sandbox) mod test_support;
#[cfg(test)]
mod tests;
