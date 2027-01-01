//! Retained native pool records with the original serialized field order.

use cma_runtime_wire::{
    home_volume::{HomeVolumePolicy, HomeVolumeRequest},
    runtime::RuntimeImage,
};
use serde::{Deserialize, Serialize};

use super::model_records_policy::{pool_generation_is_zero, pool_logical_shape_matches};
use super::pod_policy::NativePoolPodPolicy;

/// A native pool is defined by an immutable image, resources and initialized disk.
/// User-facing profiles and tenant runtime configuration never enter its template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolSpec {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cold_canary: bool,
    /// Monotonic pool generation used when a retired configuration is intentionally recreated.
    /// Generation 0 is omitted on serialization so historical digests stay byte-identical.
    #[serde(default, skip_serializing_if = "pool_generation_is_zero")]
    pub generation: u64,
    pub image: RuntimeImage,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub home: HomeVolumePolicy,
}

impl NativePoolSpec {
    /// True when two specs represent the same logical runtime shape regardless of generation.
    // formal: core — Forward equality of the original image and Home policy with the actual canary and resource values. | agent_sandbox::pool::model_records_policy::pool_logical_shape_matches
    pub fn same_logical_shape(&self, other: &Self) -> bool {
        pool_logical_shape_matches(
            (self.cold_canary, self.cpu_millis, self.memory_mib),
            (other.cold_canary, other.cpu_millis, other.memory_mib),
            self.image == other.image,
            self.home == other.home,
        )
    }

    /// Return a copy of this spec bound to a specific pool generation.
    // formal: no decision — Copy the original spec and replace only its generation.
    pub fn with_generation(&self, generation: u64) -> Self {
        let mut next = self.clone();
        next.generation = generation;
        next
    }
}

/// Persist before the initial configure call, including deployment Pod defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolConfiguration<Spec, PodPolicy> {
    pub spec: Spec,
    pub pod_policy: PodPolicy,
    pub namespace: String,
    pub deployment: String,
    pub config_sha256: String,
}

/// Persist before creating a claim. Replacement pool/template UIDs cannot inherit it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolBinding<Spec, Network> {
    pub spec: Spec,
    pub pod_policy: NativePoolPodPolicy<Network>,
    pub name: String,
    pub uid: String,
    pub template_name: String,
    pub template_uid: String,
    pub config_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolClaim<Request> {
    pub request: Request,
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub sandbox_name: Option<String>,
}

/// Durable authority for one logical Sandbox generation, recorded before claim I/O.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolClaimRequest<Spec, Network> {
    pub pool: NativePoolBinding<Spec, Network>,
    pub home: HomeVolumeRequest,
    pub runtime_generation: u64,
}

/// Validates the concrete spec and Pod policy supplied by the provider facade.
pub trait NativePoolClaimAdmission<Network>: Sized {
    type Error;

    fn validate_claim(
        binding: &NativePoolBinding<Self, Network>,
        home: &HomeVolumeRequest,
        runtime_generation: u64,
    ) -> Result<(), Self::Error>;
}

impl<Spec: NativePoolClaimAdmission<Network>, Network> NativePoolClaimRequest<Spec, Network> {
    // formal: no decision — Forward the original binding, Home request and generation to the concrete admission method.
    pub fn validate(&self) -> Result<(), Spec::Error> {
        Spec::validate_claim(&self.pool, &self.home, self.runtime_generation)
    }
}
