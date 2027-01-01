//! Hosted sandbox provider lifecycle client.

#[path = "home_volumes_caller.rs"]
mod home_volumes;

pub use cma_sandbox_adapter::SandboxClient;
pub use home_volumes::PersistentHomeVolumes;
pub use cma_sandbox_adapter::provider_model::{
    Pagination, ProviderEndpoint, ProviderError, ProviderImage, ProviderSandbox,
    ProviderSandboxRequest, ProviderSandboxStatus,
};
pub use cma_sandbox_adapter::BatchSandboxReclaimer;
pub use cma_sandbox_adapter::provider_volumes::{ProviderPersistentVolumeClaim, ProviderVolume};

pub(crate) use cma_sandbox_adapter::{dispatch_marker, DISPATCH_LABEL};
