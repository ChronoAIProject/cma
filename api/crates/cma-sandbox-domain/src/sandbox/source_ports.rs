use super::failed_provision::FailedProvisionValidation;
use super::retained_runtime_transition::RetainedRuntimeTransitionValidation;
use super::*;
use crate::failed_provision_record::SandboxFailedRuntimeProvision;
use crate::profiles::WorkspaceProfileRef;
use cma_types::{SandboxId, SubjectId};

impl<Request: ProviderRequest> LifecycleMetadataSource<Request> for Sandbox<Request> {
    fn metadata_id(&self) -> &cma_types::SandboxId {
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

impl<Request: ProviderRequest> SandboxRotationSource for Sandbox<Request> {
    fn rotation_identity_source(&self) -> SandboxRotationSourceView<'_> {
        SandboxRotationSourceView {
            id: &self.id,
            owner: &self.owner,
            profile_id: &self.profile.id,
            profile_revision: self.profile.revision,
            profile_digest: &self.profile.digest,
        }
    }
}

impl<Request: ProviderRequest> crate::workspace::WorkspaceSandbox for Sandbox<Request> {
    fn sandbox_id(&self) -> &SandboxId {
        &self.id
    }
    fn owner(&self) -> &SubjectId {
        &self.owner
    }
    fn status(&self) -> SandboxStatus {
        self.status
    }
    fn workspace_profiles(&self) -> &[WorkspaceProfileRef] {
        &self.profile.content.workspace_profiles
    }
}
