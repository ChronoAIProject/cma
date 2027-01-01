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

pub use cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim;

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

    fn validate_home_origin(
        origin: &cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<
            NativePoolClaimRequest<Self, Network>,
        >,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error>;
}

impl<Spec: NativePoolClaimAdmission<Network>, Network> NativePoolClaimRequest<Spec, Network> {
    // formal: no decision — Forward the original binding, Home request and generation to the concrete admission method.
    pub fn validate(&self) -> Result<(), Spec::Error> {
        Spec::validate_claim(&self.pool, &self.home, self.runtime_generation)
    }
}

impl<Spec, Network> cma_runtime_wire::home_volume::HomeVolumeAuthority
    for NativePoolClaimRequest<Spec, Network>
where
    Spec: NativePoolClaimAdmission<Network>,
    Spec::Error: From<cma_runtime_wire::runtime_failure::WireValueError>,
    Self: Serialize,
{
    type Error = Spec::Error;

    // formal: no decision — Borrow the original retained Home request.
    fn home_request(&self) -> &HomeVolumeRequest {
        &self.home
    }

    // formal: no decision — Forward the same retained Home receipt and original request.
    fn validate_receipt(
        receipt: &cma_runtime_wire::home_volume::HomeVolumeReceipt<Self>,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        cma_sandbox_contract::home_volume::validate_receipt(receipt, request)
    }

    // formal: no decision — Hash the exact retained Home attachment using its checked authority.
    fn attachment_identity(
        attachment: &cma_runtime_wire::home_volume::HomeVolumeAttachment<Self>,
    ) -> Result<String, Self::Error> {
        cma_sandbox_contract::home_volume::attachment_identity(attachment)
    }

    // formal: no decision — Validate the same retained attachment and supplied Sandbox.
    fn validate_attachment(
        attachment: &cma_runtime_wire::home_volume::HomeVolumeAttachment<Self>,
        sandbox_id: &str,
    ) -> Result<(), Self::Error> {
        cma_sandbox_contract::home_volume::validate_attachment(attachment, sandbox_id)
    }

    // formal: no decision — Forward the full origin and original provider scope to the concrete admission.
    fn validate_origin(
        origin: &cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<Self>,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        Spec::validate_home_origin(origin, namespace, controller, request)
    }

    // formal: core — Check the original assigned Sandbox name before adding its fixed storage prefix. | Wire DNS label validation | cma_sandbox_contract::assigned_home::assigned_sandbox_name
    fn storage_reference(
        origin: &cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<Self>,
    ) -> Result<String, Self::Error> {
        let name = cma_sandbox_contract::assigned_home::assigned_sandbox_name(
            origin.claim.sandbox_name.as_deref(),
        ).ok_or_else(|| {
            cma_runtime_wire::runtime_failure::WireValueError::Rejected("native home has no assigned Sandbox".into())
        })?;
        Ok(format!("home-{name}"))
    }
}

impl<Spec, Network> cma_runtime_wire::home_snapshot::HomeSnapshotPolicy
    for NativePoolClaimRequest<Spec, Network>
where
    Spec: NativePoolClaimAdmission<Network>,
    Spec::Error: From<cma_runtime_wire::runtime_failure::WireValueError>,
    Self: Serialize,
{
    // formal: no decision — Pass the exact retained capture request to the checked snapshot policy.
    fn validate_snapshot(
        request: &cma_runtime_wire::home_snapshot::HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error> {
        cma_sandbox_contract::home_snapshot::validate_snapshot(request)
    }

    // formal: no decision — Pass the exact retained capture request to the original digest.
    fn snapshot_digest(request: &cma_runtime_wire::home_snapshot::HomeSnapshotRequest<Self>) -> String {
        cma_sandbox_contract::home_snapshot::snapshot_digest(request)
    }

    // formal: no decision — Pass the exact receipt and retained capture request together.
    fn validate_snapshot_receipt(
        receipt: &cma_runtime_wire::home_snapshot::HomeSnapshotReceipt,
        request: &cma_runtime_wire::home_snapshot::HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error> {
        cma_sandbox_contract::home_snapshot::validate_snapshot_receipt(receipt, request)
    }
}
