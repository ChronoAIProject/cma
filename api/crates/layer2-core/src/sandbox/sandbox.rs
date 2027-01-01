use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

pub type Sandbox = cma_sandbox_domain::sandbox::Sandbox<NativePoolClaimRequest>;
pub use cma_sandbox_domain::sandbox::{RuntimeBinding, SandboxLifecycleBlocker, SandboxLimits, TypedFailure};
