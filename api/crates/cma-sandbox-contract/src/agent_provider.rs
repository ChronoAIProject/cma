#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_provider_spec.rs");

/// Provider-owned connection identifiers consumed by the neutral profile policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelConnectionServices {
    pub managed: &'static str,
    pub legacy_managed: &'static str,
    /// An internal connection requirement, never an AgentKey service grant.
    pub subscription: &'static str,
}

impl ModelConnectionServices {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_service_matches(self, service, result)))]
    pub fn contains(self, service: &str) -> bool {
        [self.managed, self.legacy_managed, self.subscription].contains(&service)
    }
}

pub const SERVICE_PROXY_ENV_NAME: &str = "NYXID_URL";
pub const SERVICE_CREDENTIAL_ENV_NAME: &str = "NYXID_ACCESS_TOKEN";

/// Runtime-owned service credential settings that profiles may not override.
pub const SERVICE_CREDENTIAL_ENVIRONMENT_NAMES: &[&str] =
    &[SERVICE_PROXY_ENV_NAME, SERVICE_CREDENTIAL_ENV_NAME];
