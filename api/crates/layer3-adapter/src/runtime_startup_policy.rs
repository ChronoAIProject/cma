//! Read back the effective startup policy from an identified Supervisor process.

use crate::{
    AdapterError, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatusRequest,
};

pub(crate) use cma_runtime_wire::runtime_startup_policy::MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES;
pub use cma_runtime_wire::runtime_startup_policy::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE;

pub(crate) use cma_sandbox_contract::runtime_startup_policy::running_image_matches;

pub type RetainedStartupPolicyReadback<'a> =
    cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyReadback<
        'a,
        RuntimeStatusRequest,
    >;
pub use cma_sandbox_contract::runtime_startup_policy::{
    RetainedStartupPolicyExpectation, RetainedStartupPolicyPredecessor,
    RetainedStartupPolicyUpgrade,
};

pub use cma_runtime_wire::runtime_startup_policy::RuntimeStartupPolicyObservation;

/// The native Pod observed for an authenticated Runtime boot on its retained Home.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimePod {
    pub sandbox_id: String,
    pub runtime_id: String,
    pub member_uid: String,
    pub pod_uid: String,
    pub generation: u64,
    pub boot_id: String,
    pub home_identity: String,
    pub request_sha256: String,
}

/// Identity of the single verified successor observed over the retained Home.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimeReplacement {
    pub member_uid: String,
    pub resource_version: String,
    pub pod_uid: String,
    pub generation: u64,
    pub boot_id: String,
    pub home_identity: String,
}

/// Inspect and replace one retained runtime under its admitted startup policy.
#[async_trait::async_trait]
pub trait RetainedStartupPolicyControl: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor>;

    // formal: no decision — Providers without qualified native Pod identity supply no captured Pod.
    async fn capture_retained_runtime_pod(
        &self,
        _request: &RuntimeAdoptionRequest,
        _boot: &str,
    ) -> Result<Option<RetainedRuntimePod>> {
        Ok(None)
    }

    /// Verify complete absence at the version of the stopped predecessor.
    // formal: no decision — Use the ordinary provider refusal when complete evidence is unavailable.
    async fn verify_retained_predecessor_absent(
        &self,
        _request: &RuntimeAdoptionRequest,
        _stopped: &RetainedStartupPolicyPredecessor,
        _captured: &RetainedRuntimePod,
    ) -> Result<()> {
        Err(AdapterError::Unsupported(
            "complete retained predecessor observation".into(),
        ))
    }

    /// Bracket the admitted replacement boot with complete Pod ownership checks.
    // formal: no decision — Use the ordinary provider refusal when replacement evidence is unavailable.
    async fn observe_retained_replacement(
        &self,
        _request: &RuntimeAdoptionRequest,
        _captured: &RetainedRuntimePod,
        _current_boot: &str,
    ) -> Result<RetainedRuntimeReplacement> {
        Err(AdapterError::Unsupported(
            "retained runtime replacement observation".into(),
        ))
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle>;

    /// Apply the admitted image and generation to the exact stopped runtime.
    /// Success requires the provider to preserve the stopped state.
    async fn park_retained_runtime_policy(
        &self,
        _request: &RuntimeAdoptionRequest,
        _admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        Err(AdapterError::Unsupported(
            "park retained runtime startup policy".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<RuntimeStartupPolicyObservation>;
}
