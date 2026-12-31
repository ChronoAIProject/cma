//! Closed aggregate predicates for launch-driven sandbox recovery.

use crate::sandbox::ProviderRequest;

use super::{
    lifecycle::ActiveOpLease,
    Sandbox, SandboxModelError, SandboxStatus,
};

mod initial;
mod rules;

#[doc(hidden)]
pub use initial::{initial_lifecycle_matches, InitialLifecycle};

#[cfg(verus_keep_ghost)]
pub use rules::{launch_initial_credential_rule, launch_replay_route_rule, launch_settled_credential_rule};

pub use crate::sandbox_origin::valid_origin_text as valid_launch_id;
#[doc(hidden)]
pub use rules::{
    failed_service_grant_is_bound, initial_credential_matches, launch_bound_time_matches,
    launch_credential_time_matches, launch_origin_matches, launch_replay_route,
    launch_authority_matches, launch_replay_credentials_match, plan_launch_repair, LaunchRepairChange,
    launch_runtime_details_match, launch_failure_is_eligible, launch_repair_work_matches,
    launch_replay_is_admitted, LaunchWorkObservation, launch_runtime_candidate,
    launch_scoped_home, launch_checked_runtime, validated_launch_candidate, install_launch_change,
    next_launch_repair_revision, provision_replay_credential, repair_work_is_quiescent,
    settled_replay_credential, launch_runtime_identity_matches,
    sign_in_matches_model, unique_reached_service, valid_safe_text, valid_work_schedule,
    LaunchCredentialSnapshot, LaunchRepairReplay, ReplayCredentialAuthority,
};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Replay the launch repair transition under a store-issued provisioning lease.
    pub fn repair_service_grant_failure(
        &mut self,
        launch_id: &str,
        requested_at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if !self.has_exact_launch_origin(launch_id) || !self.service_grant_failure_is_repairable() {
            return Err(invalid_launch_recovery());
        }
        let change = plan_launch_repair(requested_at, self.operation_lease(), lease, self.revision)?;
        let mut next = self.clone();
        // The initial lifecycle check has already excluded any committed Revive failure.
        install_launch_change(
            change,
            &mut next.revision,
            &mut next.status,
            &mut next.failure,
            &mut next.updated_at,
            &mut next.work.ready_at,
            &mut next.work.attempts,
            &mut next.work.lease,
            &mut next.lifecycle.op_lease,
        );
        let validation = next.validate();
        *self = validated_launch_candidate(next, validation)?;
        Ok(())
    }

    pub fn service_grant_failure_is_repairable(&self) -> bool {
        if !launch_failure_is_eligible(self.status, &self.failure, &self.credential.reaches)
            || !self.has_unchanged_initial_lifecycle()
            || !self.has_valid_retained_runtime()
        {
            return false;
        }
        let operation = self.operation_lease().map(ActiveOpLease::observe);
        launch_repair_work_matches(
            self.launch_work_observation(operation.as_ref()),
            self.launch_credential_evidence(),
            self.profile.content.model_access,
        )
    }

    pub fn is_post_install_repair_replay(&self) -> bool {
        if !self.has_unchanged_initial_lifecycle() || !self.has_valid_retained_runtime() {
            return false;
        }
        let operation = self.operation_lease().map(ActiveOpLease::observe);
        launch_replay_is_admitted(
            self.launch_work_observation(operation.as_ref()),
            self.status,
            self.launch_credential_evidence(),
            &self.credential.source,
            self.profile.content.model_access,
            &self.updated_at,
        )
    }

    // formal: no decision — Borrow the original work fields and the retained lease observation.
    fn launch_work_observation<'a>(
        &'a self,
        operation: Option<&'a crate::lease::LeaseObservation<'a>>,
    ) -> LaunchWorkObservation<'a> {
        LaunchWorkObservation {
            ready_at: &self.work.ready_at,
            next_fence: self.work.next_fence,
            worker: &self.work.lease,
            attempts: self.work.attempts,
            operation,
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

    // formal: core — Borrow each initial lifecycle field and compare the actual runtime generation. | sandbox::launch_recovery::initial::initial_lifecycle_matches
    fn has_unchanged_initial_lifecycle(&self) -> bool {
        let crate::lifecycle_metadata::SandboxLifecycleMetadata {
            next_authority,
            retirement_archive,
            interruption,
            home: _,
            home_recovery,
            home_restore,
            superseded_homes,
            runtime_generation_high_water,
            runtime_provision,
            failed_provision,
            suspended_runtime,
            checkpoint_capture,
            background_checkpoint,
            checkpoint_epoch_high_water,
            checkpoint_capture_completed_at,
            checkpoints,
            paused_notice,
            rotation,
            runtime_update,
            pending_followup_update,
            op_lease: _,
            committed_revive_failure,
            owner_slot_released,
            rollback_image,
            settled_rollback_update,
            runtime_image_origin,
            trigger_machine_image,
            retained_startup_policy,
            custom_runtime,
            runtime_migration_admission,
            unpublished_recovery,
            unpublished_recovery_attempted,
        } = &self.lifecycle;
        initial_lifecycle_matches(&InitialLifecycle {
            runtime: self.runtime.as_ref(),
            high_water: *runtime_generation_high_water,
            next_authority: *next_authority,
            checkpoint_epoch: *checkpoint_epoch_high_water,
            rotations: rotation.rotations,
            owner_slot_released: *owner_slot_released,
            settled_rollback_update: *settled_rollback_update,
            unpublished_recovery_attempted: *unpublished_recovery_attempted,
            committed_revive_failure: committed_revive_failure.as_ref(),
            suspended_runtime: suspended_runtime.as_deref(),
            retirement_archive: retirement_archive.as_ref(),
            interruption: interruption.as_ref(),
            home_recovery: home_recovery.as_ref(),
            home_restore: home_restore.as_ref(),
            superseded_homes: superseded_homes,
            runtime_provision: runtime_provision.as_ref(),
            failed_provision: failed_provision.as_ref(),
            checkpoint_capture: checkpoint_capture.as_ref(),
            background_checkpoint: background_checkpoint.as_ref(),
            latest: checkpoints.latest.as_ref(),
            previous: checkpoints.previous.as_ref(),
            runtime_update: runtime_update.as_ref(),
            pending_followup_update: pending_followup_update.as_ref(),
            runtime_image_origin: runtime_image_origin.as_ref(),
            retained_startup_policy: retained_startup_policy.as_ref(),
            custom_runtime: custom_runtime.as_ref(),
            runtime_migration_admission: runtime_migration_admission.as_ref(),
            unpublished_recovery: unpublished_recovery.as_ref(),
            checkpoint_capture_completed_at: checkpoint_capture_completed_at.as_deref(),
            rotated_at: rotation.rotated_at.as_deref(),
            paused_notice: paused_notice.as_deref(),
            rollback_image: rollback_image.as_deref(),
            trigger_machine_image: trigger_machine_image.as_deref(),
            retired_at: self.retired_at.as_deref(),
            purge_after: self.purge_after.as_deref(),
        })
    }

    fn has_valid_retained_runtime(&self) -> bool {
        let runtime = self.runtime.as_ref();
        let home = self.lifecycle.home.as_deref();
        let attachment = runtime.zip(home).and_then(|(_, home)| home.attachment());
        let Some((runtime, home, attachment)) = launch_runtime_candidate(
            runtime,
            self.lifecycle.runtime_generation_high_water,
            home,
            attachment.as_ref(),
        ) else {
            return false;
        };
        if !launch_scoped_home(home.validate(&self.id), attachment.request.scope.as_ref()) {
            return false;
        }
        let validation = attachment.validate_for(self.id.as_str());
        let identity = validation.is_ok().then(|| attachment.identity());
        launch_checked_runtime(validation, identity, runtime, self.work.execution, &self.updated_at)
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
}

// formal: no decision — Construct the fixed launch-recovery validation error.
const fn invalid_launch_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.launch_recovery")
}
