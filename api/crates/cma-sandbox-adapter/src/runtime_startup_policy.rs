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

/// Inspect and replace one retained runtime under its admitted startup policy.
#[async_trait::async_trait]
pub trait RetainedStartupPolicyControl: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor>;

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
