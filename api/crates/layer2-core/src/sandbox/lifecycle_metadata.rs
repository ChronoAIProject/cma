//! Durable Sandbox metadata for retained Home and numbered operations.

use cma_sandbox_domain::lease::LeaseObservation;
use cma_sandbox_domain::sandbox_lifecycle_order::{sandbox_lifecycle_order, SandboxLifecycleStage};
use cma_sandbox_domain::sandbox_lifecycle_validation::{
    lifecycle_capture_stamp, lifecycle_home_recovery, lifecycle_pause, lifecycle_recovery_attempt,
    lifecycle_retained_home, lifecycle_update_failure, numbered_lifecycle, numbered_lifecycle_home,
    numbered_lifecycle_lease, NumberedLifecycle,
};
use serde::{Deserialize, Serialize};

use super::lifecycle::ActiveOpLease;
use super::{
    Sandbox, SandboxCheckpointCapture, SandboxCheckpointHistory, SandboxModelError,
    SandboxRotationAccounting, SandboxRuntimeProvisionReservation,
};

/// All durable lifecycle data that is not part of runtime or credential authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxLifecycleMetadata {
    pub next_authority: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_archive: Option<super::retirement_archive::RetirementArchiveRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<super::SandboxInterruption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Box<super::SandboxHome>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_recovery: Option<Box<super::SandboxHomeRecovery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_restore: Option<Box<super::SandboxHomeRestore>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_homes: Vec<super::SandboxSupersededHome>,
    #[serde(default)]
    pub runtime_generation_high_water: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_provision: Option<SandboxRuntimeProvisionReservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_provision: Option<Box<super::SandboxFailedRuntimeProvision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_runtime: Option<Box<super::RuntimeBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_capture: Option<SandboxCheckpointCapture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_checkpoint: Option<Box<super::SandboxBackgroundCheckpoint>>,
    #[serde(default, skip_serializing_if = "checkpoint_epoch_is_unreserved")]
    pub checkpoint_epoch_high_water: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_capture_completed_at: Option<String>,
    #[serde(default)]
    pub checkpoints: SandboxCheckpointHistory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_notice: Option<String>,
    #[serde(default)]
    pub rotation: SandboxRotationAccounting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_update: Option<super::SandboxRuntimeUpdateState>,
    /// Hydrated from the store's canonical lifecycle metadata on reads.
    #[serde(skip)]
    pub pending_followup_update: Option<super::lifecycle::PendingFollowupUpdate>,
    /// Hydrated from the store's retained operation lease on reads.
    #[serde(skip)]
    pub op_lease: Option<super::lifecycle::ActiveOpLease>,
    /// Read-only failure of the retained Revive at its terminal write fence.
    #[serde(skip)]
    pub committed_revive_failure: Option<(u64, &'static str)>,
    /// Hydrated from the store's retirement settlement marker.
    #[serde(skip)]
    pub owner_slot_released: bool,
    /// Hydrated from the store's original image pin for an admitted update.
    #[serde(skip)]
    pub rollback_image: Option<String>,
    /// Hydrated from the store's terminal rollback receipt for legacy stuck rows.
    #[serde(skip)]
    pub settled_rollback_update: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_image_origin: Option<super::SandboxRuntimeImageOrigin>,
    /// The Machine release selected at Launch admission, outside the immutable Trigger profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_machine_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_startup_policy: Option<Box<super::RetainedRuntimePolicyBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_runtime: Option<Box<super::SandboxCustomRuntimeState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_migration_admission: Option<Box<super::store::RuntimeMigrationAdmissionBasis>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished_recovery: Option<Box<super::SandboxUnpublishedRecoveryState>>,
    /// Remains set until this recovery incident succeeds or is explicitly retired.
    #[serde(default, skip_serializing_if = "recovery_not_attempted")]
    pub unpublished_recovery_attempted: bool,
}

fn checkpoint_epoch_is_unreserved(epoch: &u64) -> bool {
    *epoch == 0
}

fn recovery_not_attempted(attempted: &bool) -> bool {
    !attempted
}

impl Default for SandboxLifecycleMetadata {
    fn default() -> Self {
        Self {
            next_authority: 1,
            retirement_archive: None,
            interruption: None,
            home: None,
            home_recovery: None,
            home_restore: None,
            superseded_homes: Vec::new(),
            runtime_generation_high_water: 0,
            runtime_provision: None,
            failed_provision: None,
            suspended_runtime: None,
            checkpoint_capture: None,
            background_checkpoint: None,
            checkpoint_epoch_high_water: 0,
            checkpoint_capture_completed_at: None,
            checkpoints: SandboxCheckpointHistory::default(),
            paused_notice: None,
            rotation: SandboxRotationAccounting::default(),
            runtime_update: None,
            pending_followup_update: None,
            op_lease: None,
            owner_slot_released: false,
            rollback_image: None,
            settled_rollback_update: false,
            committed_revive_failure: None,
            runtime_image_origin: None,
            trigger_machine_image: None,
            retained_startup_policy: None,
            custom_runtime: None,
            runtime_migration_admission: None,
            unpublished_recovery: None,
            unpublished_recovery_attempted: false,
        }
    }
}

impl SandboxLifecycleMetadata {
    // formal: open — Check numbered custody and return the first error across the retained lifecycle stages. | Concrete Layer 2 and provider records | The Domain lifecycle order rule preserves the original stage order. The concrete stage calls still require containing qualification. | sandbox::lifecycle_tests::sandbox_validation_returns_the_first_invalid_retained_stage
    pub fn validate(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        let held = sandbox.in_flight_operation().map(ActiveOpLease::observe);
        let numbered = match numbered_lifecycle(sandbox.status, held.as_ref())
            .map_err(|()| invalid_lifecycle())?
        {
            NumberedLifecycle::Outside(lease) => lease,
            NumberedLifecycle::Required(lease) => {
                self.validate_numbered_operation(sandbox, lease)?;
                Some(lease)
            }
        };
        use SandboxLifecycleStage::*;
        sandbox_lifecycle_order(|stage| match stage {
            HomeRestore => sandbox.validate_home_restore(),
            RetirementArchive => sandbox.validate_retirement_archive(),
            ImageOrigin => sandbox.validate_runtime_image_origin(),
            CustomRuntime => sandbox.validate_custom_runtime(),
            SuspendedRuntime => sandbox.validate_suspended_runtime(),
            FailedProvision => self
                .failed_provision
                .as_ref()
                .map_or(Ok(()), |failed| failed.validate_for(sandbox)),
            UnpublishedRecovery => self
                .unpublished_recovery
                .as_ref()
                .map_or(Ok(()), |recovery| recovery.validate_for(sandbox)),
            RecoveryAttempt => {
                lifecycle_recovery_attempt(self.unpublished_recovery_attempted, numbered)
                    .then_some(())
                    .ok_or_else(invalid_lifecycle)
            }
            RuntimeUpdate => self.validate_runtime_update(sandbox),
            Interruption => self
                .interruption
                .as_ref()
                .map_or(Ok(()), |interruption| interruption.validate()),
            BackgroundCheckpoint => self
                .background_checkpoint
                .as_ref()
                .map_or(Ok(()), |capture| capture.validate(sandbox)),
            HomeRecovery => self.validate_retained_home_recovery(sandbox, numbered),
            RetainedHome => self.validate_retained_home(sandbox),
            CaptureStamp => lifecycle_capture_stamp(
                self.next_authority,
                self.checkpoint_capture_completed_at.as_deref(),
            )
            .then_some(())
            .ok_or_else(invalid_lifecycle),
            CheckpointHistory => self.checkpoints.validate(),
            Rotation => self.rotation.validate(),
            Pause => lifecycle_pause(
                sandbox.status,
                self.paused_notice.as_deref(),
                self.checkpoints.latest.as_ref(),
                self.home_recovery.as_ref(),
            )
            .then_some(())
            .ok_or_else(invalid_lifecycle),
        })
    }

    // formal: open — Validate the retained update before its failed stamp and transition. | Optional Layer 2 update and transition | Call the original update validator before lifecycle_update_failure and the retained transition validator. | sandbox::runtime_update_settled_rollback_tests::failed_at_validation_matrix_enforces_terminal_failure_invariants
    fn validate_runtime_update(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        if let Some(update) = &self.runtime_update {
            update.validate()?;
            if let Some(request) = &update.request {
                if !lifecycle_update_failure(sandbox.status, request.failed_at.as_deref()) {
                    return Err(invalid_lifecycle());
                }
                if let Some(retained) = &request.retained_transition {
                    retained.validate_for(sandbox, request)?;
                }
            }
        }
        Ok(())
    }

    // formal: open — Validate the retained Home recovery before admitting its operation route. | Optional Layer 2 Home recovery | Bind the original recovery and lease to the Home validator and lifecycle_home_recovery in order. | sandbox::lifecycle_tests::pause_reserves_one_numbered_operation_and_retains_home_identity
    fn validate_retained_home_recovery(
        &self,
        sandbox: &Sandbox,
        numbered: Option<&LeaseObservation<'_>>,
    ) -> Result<(), SandboxModelError> {
        if let Some(recovery) = &self.home_recovery {
            recovery.validate_for(sandbox)?;
            if !lifecycle_home_recovery(
                sandbox.status,
                numbered,
                recovery.resume_pause.as_ref(),
                self.interruption.as_ref(),
                self.unpublished_recovery.as_ref(),
                self.unpublished_recovery_attempted,
            ) {
                return Err(invalid_lifecycle());
            }
        }
        Ok(())
    }

    // formal: open — Validate the original Home before observing its attachment and release. | Optional provider Home and attachment | Bind the actual Home to its validator and pass the original runtime and release evidence to lifecycle_retained_home. | sandbox::lifecycle_metadata::tests::undispatched_released_home_allowed_only_on_failed_without_runtime_or_storage
    fn validate_retained_home(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        if let Some(home) = &self.home {
            home.validate(&sandbox.id)?;
            let attachment = sandbox.runtime.as_ref().and_then(|_| home.attachment());
            if !lifecycle_retained_home(
                sandbox.status,
                sandbox.runtime.as_ref(),
                attachment,
                home.released,
                home.receipt.as_ref(),
                home.native_pool.as_ref(),
            ) {
                return Err(invalid_lifecycle());
            }
        }
        Ok(())
    }

    // formal: open — Validate the original numbered lease before the Home attachment and recovery. | Provider attachment | Bind the original lease to numbered_lifecycle_lease and the decoded original Home to numbered_lifecycle_home. | sandbox::lifecycle_tests::pause_reserves_one_numbered_operation_and_retains_home_identity
    fn validate_numbered_operation(
        &self,
        sandbox: &Sandbox,
        lease: &LeaseObservation<'_>,
    ) -> Result<(), SandboxModelError> {
        if !numbered_lifecycle_lease(lease) {
            return Err(invalid_lifecycle());
        }
        let home = self.home.as_ref().map(|home| {
            let attachment = if home.released {
                None
            } else {
                home.attachment()
            };
            (home.released, attachment)
        });
        if !numbered_lifecycle_home(sandbox.status, home, self.home_recovery.as_ref()) {
            return Err(invalid_lifecycle());
        }
        Ok(())
    }

    pub(crate) fn cancel_operation(&mut self) {
        self.failed_provision = None;
        self.unpublished_recovery = None;
        self.unpublished_recovery_attempted = false;
        self.home_recovery = None;
        self.runtime_provision = None;
        self.paused_notice = None;
    }
}

const fn invalid_lifecycle() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.lifecycle")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::runtime_update_test_support::native;
    use crate::sandbox::{SandboxHome, SandboxStatus, TypedFailure};
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    fn policy() -> HomeVolumePolicy {
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "empty".into(),
            template_generation: "seed-generation".into(),
        }
    }

    fn failed_with_undispatched_home() -> Sandbox {
        let mut value = sandbox();
        value.status = SandboxStatus::Failed;
        value.runtime = None;
        value.failure = Some(TypedFailure {
            class: "sandbox_create_refused".into(),
            detail: "Sandbox creation did not complete".into(),
        });
        let mut home = SandboxHome::reserve(&value.id, policy()).unwrap();
        home.released = true;
        value.lifecycle.home = Some(Box::new(home));
        value
    }

    #[test]
    fn undispatched_released_home_allowed_only_on_failed_without_runtime_or_storage() {
        let base = failed_with_undispatched_home();
        base.validate().unwrap();

        // Bound receipt on a Failed sandbox cannot mark home released.
        let mut bound = base.clone();
        let home = bound.lifecycle.home.as_mut().unwrap();
        home.receipt = Some(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "home-bound".into(),
            storage_generation: "gen-1".into(),
        });
        assert!(bound.validate().is_err());

        // Native pool reservation on a Failed sandbox cannot mark home released.
        let mut native_failed = native();
        native_failed.status = SandboxStatus::Failed;
        native_failed.runtime = None;
        native_failed.failure = Some(TypedFailure {
            class: "sandbox_create_refused".into(),
            detail: "Sandbox creation did not complete".into(),
        });
        let home = native_failed.lifecycle.home.as_mut().unwrap();
        home.receipt = None;
        home.released = true;
        home.native_pool.as_mut().unwrap().cleaned = true;
        assert!(native_failed.validate().is_err());

        // Non-Failed/non-Retiring/non-Retired statuses still reject released=true.
        let mut provisioning = base.clone();
        provisioning.status = SandboxStatus::Provisioning;
        provisioning.failure = None;
        assert!(provisioning.validate().is_err());

        // Retired still requires released=true.
        let mut retired = base;
        retired.status = SandboxStatus::Retired;
        retired.failure = None;
        retired.retired_at = Some(NOW.into());
        retired.validate().unwrap();
        retired.lifecycle.home.as_mut().unwrap().released = false;
        assert!(retired.validate().is_err());
    }
}
