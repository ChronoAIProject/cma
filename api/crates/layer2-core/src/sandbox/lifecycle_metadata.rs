//! Compatibility wiring for retained Sandbox lifecycle metadata.

use cma_sandbox_domain::lifecycle_metadata::LifecycleMetadataSource;
use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

use super::failed_provision::FailedProvisionValidation;
use super::retained_runtime_transition::RetainedRuntimeTransitionValidation;
use super::{
    lifecycle::ActiveOpLease, RetainedRuntimeTransition, RuntimeBinding, Sandbox,
    SandboxFailedRuntimeProvision, SandboxModelError, SandboxRuntimeUpdateRequest, SandboxStatus,
};

pub type SandboxLifecycleMetadata =
    cma_sandbox_domain::lifecycle_metadata::SandboxLifecycleMetadata<NativePoolClaimRequest>;

impl LifecycleMetadataSource<NativePoolClaimRequest> for Sandbox {
    fn metadata_id(&self) -> &crate::SandboxId {
        &self.id
    }
    fn metadata_status(&self) -> SandboxStatus {
        self.status
    }
    fn metadata_runtime(&self) -> Option<&RuntimeBinding> {
        self.runtime.as_ref()
    }
    fn metadata_in_flight_operation(&self) -> Option<&ActiveOpLease> {
        self.in_flight_operation()
    }
    fn validate_home_restore(&self) -> Result<(), SandboxModelError> {
        Sandbox::validate_home_restore(self)
    }
    fn validate_retirement_archive(&self) -> Result<(), SandboxModelError> {
        Sandbox::validate_retirement_archive(self)
    }
    fn validate_runtime_image_origin(&self) -> Result<(), SandboxModelError> {
        Sandbox::validate_runtime_image_origin(self)
    }
    fn validate_custom_runtime(&self) -> Result<(), SandboxModelError> {
        Sandbox::validate_custom_runtime(self)
    }
    fn validate_suspended_runtime(&self) -> Result<(), SandboxModelError> {
        Sandbox::validate_suspended_runtime(self)
    }
    fn validate_failed_provision(
        &self,
        failed: &SandboxFailedRuntimeProvision,
    ) -> Result<(), SandboxModelError> {
        failed.validate_for(self)
    }
    fn validate_retained_transition(
        &self,
        retained: &RetainedRuntimeTransition,
        request: &SandboxRuntimeUpdateRequest,
    ) -> Result<(), SandboxModelError> {
        retained.validate_for(self, request)
    }
}

#[cfg(test)]
#[path = "lifecycle_metadata_tests.rs"]
mod tests;
