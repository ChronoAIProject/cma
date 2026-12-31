//! Closed aggregate predicates for launch-driven sandbox recovery.

use crate::sandbox::ProviderRequest;
use cma_types::seconds_from_rfc3339;

use super::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    Sandbox, SandboxCredentialAuthority, SandboxModelError, SandboxStatus,
};

mod rules;

pub use crate::sandbox_origin::valid_origin_text as valid_launch_id;
#[doc(hidden)]
pub use rules::{
    failed_service_grant_is_bound, initial_credential_matches, launch_bound_time_matches,
    launch_credential_time_matches, launch_origin_matches, launch_replay_route,
    next_launch_repair_revision, provision_replay_credential, repair_work_is_quiescent,
    settled_replay_credential, launch_runtime_identity_matches,
    sign_in_matches_model, unique_reached_service, valid_safe_text, valid_work_schedule,
    LaunchCredentialSnapshot, LaunchRepairReplay, ReplayCredentialAuthority,
};

const MAX_RUNTIME_VALUE_BYTES: usize = 512;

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
        next.revision = next_launch_repair_revision(next.revision).ok_or_else(invalid_launch_recovery)?;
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
            && failed_service_grant_is_bound(&self.failure, &self.credential.reaches)
            && self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_initial_credential_state()
            && repair_work_is_quiescent(
                self.operation_lease().map(ActiveOpLease::observe).as_ref(),
                &self.work.lease,
                self.work.attempts,
                &self.work.ready_at,
            )
    }

    pub fn is_post_install_repair_replay(&self) -> bool {
        self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_structurally_valid_work()
            && match launch_replay_route(
                self.status,
                self.operation_lease().map(ActiveOpLease::observe).as_ref(),
                self.work.attempts,
            ) {
                LaunchRepairReplay::Provisioning => {
                    self.has_initial_credential_state()
                        || provision_replay_credential(self.launch_credential_evidence()).is_some_and(
                            |plan| {
                                self.valid_current_authority(plan.authority, plan.generation)
                                    && self.sign_in_matches_profile()
                            },
                        )
                }
                LaunchRepairReplay::Settled => self.has_current_credential(),
                LaunchRepairReplay::Ineligible => false,
            }
    }

    // formal: core — Compare the original Trigger origin and the supplied launch text. | sandbox::launch_recovery::rules::launch_origin_matches
    pub fn has_exact_launch_origin(&self, launch_id: &str) -> bool {
        launch_origin_matches(&self.origin, launch_id)
    }

    // formal: core — Pass the stored origin to its tag and text rule. | sandbox_origin::SandboxOrigin::is_valid
    pub fn has_structurally_valid_origin(&self) -> bool {
        self.origin.is_valid()
    }

    // formal: core — Pass the original work schedule, high-water fence and lease to their rule. | sandbox::launch_recovery::rules::valid_work_schedule
    pub fn has_structurally_valid_work(&self) -> bool {
        valid_work_schedule(self.work.ready_at.as_str(), self.work.next_fence, &self.work.lease)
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
        let Some(home) = self.lifecycle.home.as_ref() else {
            return false;
        };
        let Some(attachment) = home.attachment() else {
            return false;
        };
        launch_runtime_identity_matches(runtime, self.lifecycle.runtime_generation_high_water)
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
            && launch_bound_time_matches(&runtime.bound_at, &self.updated_at)
    }

    // formal: core — Check the original credential state against the actual profile access mode. | sandbox::launch_recovery::rules::initial_credential_matches
    fn has_initial_credential_state(&self) -> bool {
        initial_credential_matches(
            self.launch_credential_evidence(),
            self.profile.content.model_access,
        )
    }

    fn has_current_credential(&self) -> bool {
        settled_replay_credential(self.launch_credential_evidence()).is_some_and(|plan| {
            self.valid_current_authority(plan.authority, plan.generation)
                && self.sign_in_matches_profile()
        })
    }

    // formal: no decision — Borrow the seven original credential fields for replay checks.
    fn launch_credential_evidence(&self) -> LaunchCredentialSnapshot<'_> {
        LaunchCredentialSnapshot {
            reaches: &self.credential.reaches,
            generation: self.credential.key_generation,
            delivered: self.credential.delivered,
            current: &self.credential.current,
            pending: &self.credential.pending,
            revocations: &self.credential.revoke_debt,
            sign_in: self.credential.sign_in,
        }
    }

    fn valid_current_authority(
        &self,
        authority: &SandboxCredentialAuthority,
        generation: u64,
    ) -> bool {
        authority.generation == generation
            && valid_safe_text(&authority.provider_key_id, MAX_RUNTIME_VALUE_BYTES)
            && self.credential.source.accepts(authority)
            && launch_credential_time_matches(&self.credential.source, authority, &self.updated_at)
    }

    // formal: core — Compare the stored sign-in state and the profile access mode. | sandbox::launch_recovery::rules::sign_in_matches_model
    fn sign_in_matches_profile(&self) -> bool {
        sign_in_matches_model(self.profile.content.model_access, self.credential.sign_in)
    }
}

// formal: no decision — Construct the fixed launch-recovery validation error.
const fn invalid_launch_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.launch_recovery")
}
