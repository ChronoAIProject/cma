//! Hosted sandbox provider lifecycle client.

mod client;
mod home_volumes;
mod metadata;
mod model;
mod reclaimer;
pub mod retained_receiver_rules;
mod volumes;

pub use client::SandboxClient;
pub use home_volumes::PersistentHomeVolumes;
pub use model::{
    Pagination, ProviderEndpoint, ProviderError, ProviderImage, ProviderSandbox,
    ProviderSandboxRequest, ProviderSandboxStatus,
};
pub use reclaimer::BatchSandboxReclaimer;
pub use volumes::{ProviderPersistentVolumeClaim, ProviderVolume};

pub(crate) use client::ProviderDeleteTarget;
pub(crate) use reclaimer::finality::{dispatch_marker, DISPATCH_LABEL};

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;

#[cfg(test)]
mod reclaimer_tests;
