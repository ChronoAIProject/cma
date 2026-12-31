use super::{invalid, SandboxCustomRuntimeMigration, SandboxCustomRuntimeState};
use crate::lifecycle::{
    classify_request, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind, OpExecPhase,
};
use crate::sandbox::ProviderRequest;
use crate::sandbox::{
    Sandbox, SandboxModelError, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
    SandboxStatus,
};
use cma_types::seconds_from_rfc3339;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// `approved_target` comes from the operator service's qualified image
    /// authority, never directly from the HTTP body. Activity/child/session
    /// admission and this mutation must share the store's transaction and CAS.
    pub fn request_custom_runtime_migration(
        &mut self,
        request: SandboxCustomRuntimeMigration<Request>,
        approved_target: &str,
        at: String,
    ) -> Result<bool, SandboxModelError> {
        self.request_custom_runtime_migration_with_receipt(request, approved_target, at, |_, _| {})
    }

    /// Report a newly admitted migration after validation and before publication.
    pub fn request_custom_runtime_migration_with_receipt(
        &mut self,
        request: SandboxCustomRuntimeMigration<Request>,
        approved_target: &str,
        at: String,
        admitted: impl FnOnce(u64, u64),
    ) -> Result<bool, SandboxModelError> {
        self.validate()?;
        request.validate_for(self)?;
        if request.target_image != approved_target
            || seconds_from_rfc3339(&at).is_none()
            || seconds_from_rfc3339(&at) < seconds_from_rfc3339(&self.updated_at)
        {
            return Err(invalid());
        }
        if let Some(state) = self.lifecycle.custom_runtime.as_ref() {
            if state.migration.request_key == request.request_key {
                if state.migration != request {
                    return Err(invalid());
                }
                if state.completed_at.is_some() {
                    return Ok(false);
                }
                let update = self.runtime_update_request().ok_or_else(invalid)?;
                if update.failure.is_none() {
                    return Ok(false);
                }
                if !matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
                    || self.work.lease.is_some()
                    || update.target_version != request.target_image
                    || self.operation_lease().is_none_or(|lease| {
                        lease.op_kind != MajorOpKind::UpdateSandboxImage
                            || lease.phase != OpExecPhase::FencingRollback
                    })
                {
                    return Err(invalid());
                }
                let mut next = self.clone();
                let update = next
                    .lifecycle
                    .runtime_update
                    .as_mut()
                    .and_then(|state| state.request.as_mut())
                    .ok_or_else(invalid)?;
                update.started_at = None;
                update.failed_at = None;
                update.failure = None;
                next.lifecycle.settled_rollback_update = false;
                next.touch_custom_runtime(at)?;
                *self = next;
                return Ok(true);
            }
            if state.completed_at.is_none() || state.migration.origin != request.origin {
                return Err(invalid());
            }
        }
        let in_flight_update_target = self
            .open_runtime_update_request()
            .map(|update| update.target_version.as_str());
        let decision = classify_request(
            AdmissionState {
                sandbox: self.status,
                in_flight_update_target,
                has_working_agent: false,
            },
            AdmissionRequest::Update {
                target_image: &request.target_image,
            },
        );
        if self.revision != request.expected_revision
            || self.effective_custom_runtime_image() != Some(request.expected_image.as_str())
            || decision != AdmissionDecision::Admit
            || self.in_flight_operation().is_some()
            || self.lifecycle.checkpoint_capture.is_some()
            || self.lifecycle.runtime_provision.is_some()
            || self.lifecycle.unpublished_recovery.is_some()
            || self.work.lease.is_some()
            || self.credential.pending.is_some()
            || in_flight_update_target.is_some()
        {
            return Err(invalid());
        }
        let home = self.lifecycle.home.as_ref().ok_or_else(invalid)?;
        let binding = self.retained_runtime_binding().ok_or_else(invalid)?;
        if home.retained_native_claim().is_none()
            || binding.runtime_version != request.expected_image
        {
            return Err(invalid());
        }
        if request.expected_image == request.target_image {
            return Ok(false);
        }
        let source_generation = binding
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(invalid)?;
        let mut next = self.clone();
        next.lifecycle.settled_rollback_update = false;
        next.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: at.clone(),
            observed_version: request.target_image.clone(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: request.target_image.clone(),
                requested_at: at.clone(),
                automatic: false,
                started_at: None,
                completed_at: None,
                failed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        next.lifecycle.custom_runtime = Some(Box::new(SandboxCustomRuntimeState {
            effective_image: request.expected_image.clone(),
            migration: request,
            source_generation,
            completed_at: None,
            admission_basis: None,
        }));
        next.touch_custom_runtime(at)?;
        admitted(next.revision, source_generation);
        *self = next;
        Ok(true)
    }

    fn touch_custom_runtime(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        self.updated_at = at;
        self.validate()
    }
}
