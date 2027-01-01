//! Hosted sandbox provider lifecycle client.

#[path = "client_caller.rs"]
mod client;
mod error;
#[path = "home_volumes_caller.rs"]
mod home_volumes;
pub(crate) use cma_sandbox_adapter::provider_metadata as metadata;
#[path = "reclaimer_caller.rs"]
mod reclaimer;

pub use client::SandboxClient;
pub use home_volumes::PersistentHomeVolumes;
pub use cma_sandbox_adapter::provider_model::{
    Pagination, ProviderEndpoint, ProviderError, ProviderImage, ProviderSandbox,
    ProviderSandboxRequest, ProviderSandboxStatus,
};
pub use reclaimer::BatchSandboxReclaimer;
pub use cma_sandbox_adapter::provider_volumes::{ProviderPersistentVolumeClaim, ProviderVolume};

pub(crate) use client::ProviderDeleteTarget;
pub(crate) use reclaimer::{dispatch_marker, DISPATCH_LABEL};

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;

#[cfg(test)]
mod reclaimer_tests;
