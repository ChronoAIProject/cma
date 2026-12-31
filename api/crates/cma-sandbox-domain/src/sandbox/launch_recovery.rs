//! Closed aggregate predicates for launch-driven sandbox recovery.

use crate::sandbox::ProviderRequest;

use crate::profiles::ModelAccess;
use cma_types::seconds_from_rfc3339;

use super::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    Sandbox, SandboxCredentialAuthority, SandboxModelError, SandboxOrigin, SandboxSignInState,
    SandboxStatus, SandboxWorkState,
};

const MAX_LAUNCH_ID_BYTES: usize = 128;
const MAX_RUNTIME_VALUE_BYTES: usize = 512;
const MAX_FAILURE_DETAIL_BYTES: usize = 256;
const MAX_WORKER_HOLDER_BYTES: usize = 128;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Replay the launch repair transition under a store-issued provisioning lease.
    pub fn repair_service_grant_failure(
        &mut self,
        launch_id: &str,
        requested_at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if !self.has_exact_launch_origin(launch_id)
            || !self.service_grant_failure_is_repairable()
            || seconds_from_rfc3339(&requested_at).is_none()
        {
            return Err(invalid_launch_recovery());
        }
        self.validate_operation_successor(&lease, MajorOpKind::ProvisionSandbox)?;
        let mut next = self.clone();
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(invalid_launch_recovery)?;
        next.status = SandboxStatus::Provisioning;
        next.failure = None;
        next.updated_at = requested_at.clone();
        next.work.ready_at = requested_at;
        next.work.attempts = 0;
        next.work.lease = None;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub fn service_grant_failure_is_repairable(&self) -> bool {
        self.status == SandboxStatus::Failed
            && self.failure.as_ref().is_some_and(|failure| {
                failure.class == "service_not_granted"
                    && valid_safe_text(&failure.detail, MAX_FAILURE_DETAIL_BYTES)
                    && self
                        .credential
                        .reaches
                        .iter()
                        .filter(|service| service.as_str() == failure.detail)
                        .count()
                        == 1
            })
            && self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_initial_credential_state()
            && self.in_flight_operation().is_none()
            && self
                .operation_lease()
                .is_none_or(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
            && self.work.lease.is_none()
            && self.work.attempts == 0
            && seconds_from_rfc3339(&self.work.ready_at).is_some()
    }

    pub fn is_post_install_repair_replay(&self) -> bool {
        self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_structurally_valid_work()
            && match self.status {
                SandboxStatus::Provisioning => {
                    self.in_flight_operation().is_some_and(|lease| {
                        lease.op_kind == MajorOpKind::ProvisionSandbox
                            && lease.phase == OpExecPhase::Executing
                    }) && (self.has_initial_credential_state()
                        || self.has_pending_initial_credential()
                        || self.has_delivered_initial_credential())
                }
                SandboxStatus::Active => {
                    self.in_flight_operation().is_none()
                        && self
                            .operation_lease()
                            .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
                        && self.work.attempts == 0
                        && self.has_current_credential()
                }
                _ => false,
            }
    }

    pub fn has_exact_launch_origin(&self, launch_id: &str) -> bool {
        valid_launch_id(launch_id)
            && matches!(
                &self.origin,
                SandboxOrigin::Trigger { launch_id: bound }
                    if valid_launch_id(bound) && bound == launch_id
            )
    }

    pub fn has_structurally_valid_origin(&self) -> bool {
        match &self.origin {
            SandboxOrigin::Manual => true,
            SandboxOrigin::Trigger { launch_id } => valid_launch_id(launch_id),
            SandboxOrigin::Lifecycle { operation_id } => valid_launch_id(operation_id),
        }
    }

    pub fn has_structurally_valid_work(&self) -> bool {
        valid_work(&self.work)
    }

    fn has_unchanged_initial_lifecycle(&self) -> bool {
        let Some(generation) = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation)
        else {
            return false;
        };
        let mut expected = self.clone();
        expected.lifecycle = Default::default();
        expected.lifecycle.runtime_generation_high_water = generation;
        expected.lifecycle.home = self.lifecycle.home.clone();
        expected.hydrate_operation_lease(self.operation_lease().cloned());
        self.lifecycle == expected.lifecycle
            && self.retired_at.is_none()
            && self.purge_after.is_none()
    }

    fn has_valid_retained_runtime(&self) -> bool {
        let Some(runtime) = &self.runtime else {
            return false;
        };
        let Some(generation) = runtime.provision_generation else {
            return false;
        };
        let Some(home) = self.lifecycle.home.as_ref() else {
            return false;
        };
        let Some(attachment) = home.attachment() else {
            return false;
        };
        generation > 0
            && generation == self.lifecycle.runtime_generation_high_water
            && runtime.boot_id.is_some()
            && runtime.valid_boot_id()
            && home.validate(&self.id).is_ok()
            && attachment.request.scope.is_some()
            && attachment.validate_for(self.id.as_str()).is_ok()
            && attachment.identity().is_ok()
            && self
                .work
                .execution
                .is_some_and(|execution| execution.validate().is_ok())
            && valid_safe_text(&runtime.runtime_id, MAX_RUNTIME_VALUE_BYTES)
            && valid_safe_text(&runtime.runtime_version, MAX_RUNTIME_VALUE_BYTES)
            && seconds_from_rfc3339(&runtime.bound_at).is_some_and(|bound| {
                seconds_from_rfc3339(&self.updated_at).is_some_and(|updated| bound <= updated)
            })
    }

    fn has_initial_credential_state(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 0
            && !self.credential.delivered
            && self.credential.current.is_none()
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self.sign_in_matches_profile()
    }

    fn has_pending_initial_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 1
            && !self.credential.delivered
            && self.credential.current.is_none()
            && self.credential.revoke_debt.is_empty()
            && self
                .credential
                .pending
                .as_ref()
                .is_some_and(|authority| self.valid_current_authority(authority, 1))
            && self.sign_in_matches_profile()
    }

    fn has_delivered_initial_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 1
            && self.credential.delivered
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self
                .credential
                .current
                .as_ref()
                .is_some_and(|authority| self.valid_current_authority(authority, 1))
            && self.sign_in_matches_profile()
    }

    fn has_current_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation > 0
            && self.credential.delivered
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self.credential.current.as_ref().is_some_and(|authority| {
                self.valid_current_authority(authority, self.credential.key_generation)
            })
            && self.sign_in_matches_profile()
    }

    fn valid_current_authority(
        &self,
        authority: &SandboxCredentialAuthority,
        generation: u64,
    ) -> bool {
        authority.generation == generation
            && valid_safe_text(&authority.provider_key_id, MAX_RUNTIME_VALUE_BYTES)
            && self.credential.source.accepts(authority)
            && seconds_from_rfc3339(&authority.issued_at).is_some_and(|issued| {
                seconds_from_rfc3339(&self.updated_at).is_some_and(|updated| issued <= updated)
                    && (!self.credential.source.is_managed()
                        || seconds_from_rfc3339(&authority.expires_at)
                            .is_some_and(|expires| issued < expires))
            })
    }

    fn sign_in_matches_profile(&self) -> bool {
        matches!(
            (self.profile.content.model_access, self.credential.sign_in),
            (
                ModelAccess::ChronoaiManaged,
                SandboxSignInState::NotRequired
            ) | (
                ModelAccess::OwnCredentials,
                SandboxSignInState::Required | SandboxSignInState::Complete
            )
        )
    }
}

pub fn valid_launch_id(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_LAUNCH_ID_BYTES
        && !value.chars().any(char::is_control)
}

fn valid_work(work: &SandboxWorkState) -> bool {
    seconds_from_rfc3339(&work.ready_at).is_some()
        && work.next_fence > 0
        && work.lease.as_ref().is_none_or(|lease| {
            valid_safe_text(&lease.holder, MAX_WORKER_HOLDER_BYTES)
                && lease.fence > 0
                && lease.fence < work.next_fence
                && seconds_from_rfc3339(&lease.expires_at).is_some()
        })
}

fn valid_safe_text(value: &str, maximum_bytes: usize) -> bool {
    value.trim() == value
        && !value.is_empty()
        && value.len() <= maximum_bytes
        && !value.chars().any(char::is_control)
}

const fn invalid_launch_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.launch_recovery")
}
