//! Durable Sandbox metadata for retained Home and numbered operations.

use serde::{Deserialize, Serialize};

use crate::seconds_from_rfc3339;

use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::{
    Sandbox, SandboxCheckpointCapture, SandboxCheckpointHistory, SandboxModelError,
    SandboxRotationAccounting, SandboxRuntimeProvisionReservation, SandboxStatus,
};

const MAX_LIFECYCLE_OPERATION_ID_BYTES: usize = 256;
const MAX_PAUSED_NOTICE_BYTES: usize = 512;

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
    /// Missing service slugs and the consent link of this committed Revive only.
    #[serde(skip)]
    pub revive_consent: Option<(Vec<String>, Option<String>)>,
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
            revive_consent: None,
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
    pub fn validate(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        let numbered = sandbox.in_flight_operation().filter(|lease| {
            matches!(
                lease.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
        });
        if matches!(
            sandbox.status,
            SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating
        ) {
            self.validate_numbered_operation(sandbox, numbered.ok_or_else(invalid_lifecycle)?)?;
        }
        sandbox.validate_home_restore()?;
        sandbox.validate_retirement_archive()?;
        sandbox.validate_runtime_image_origin()?;
        sandbox.validate_custom_runtime()?;
        sandbox.validate_suspended_runtime()?;
        if let Some(failed) = &self.failed_provision {
            failed.validate_for(sandbox)?;
        }
        if let Some(recovery) = &self.unpublished_recovery {
            recovery.validate_for(sandbox)?;
        }
        if self.unpublished_recovery_attempted
            && !numbered.is_some_and(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
        {
            return Err(invalid_lifecycle());
        }
        if let Some(update) = &self.runtime_update {
            update.validate()?;
            if let Some(request) = &update.request {
                if request.failed_at.is_some() && sandbox.status == SandboxStatus::Rotating {
                    return Err(invalid_lifecycle());
                }
                if let Some(retained) = &request.retained_transition {
                    retained.validate_for(sandbox, request)?;
                }
            }
        }
        if let Some(interruption) = &self.interruption {
            interruption.validate()?;
        }
        if let Some(capture) = &self.background_checkpoint {
            capture.validate(sandbox)?;
        }
        if let Some(recovery) = &self.home_recovery {
            recovery.validate_for(sandbox)?;
            let operation_allows_home =
                numbered.is_some() || sandbox.status == SandboxStatus::Paused;
            let interrupted_pause = numbered.is_some_and(|lease| {
                (lease.op_kind == MajorOpKind::ReviveSandbox && self.interruption.is_some())
                    || (lease.op_kind == MajorOpKind::UpdateSandboxImage
                        && (self.unpublished_recovery.is_some()
                            || self.unpublished_recovery_attempted))
            });
            if !operation_allows_home || (recovery.resume_pause.is_some() && !interrupted_pause) {
                return Err(invalid_lifecycle());
            }
        }
        if let Some(home) = &self.home {
            home.validate(&sandbox.id)?;
            let released_allowed = matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            ) || (sandbox.status == SandboxStatus::Failed
                && sandbox.runtime.is_none()
                && home.receipt.is_none()
                && home.native_pool.is_none());
            if (sandbox.runtime.is_some() && home.attachment().is_none())
                || (home.released && !released_allowed)
                || (sandbox.status == SandboxStatus::Retired && !home.released)
            {
                return Err(invalid_lifecycle());
            }
        }
        if self.next_authority == 0
            || self
                .checkpoint_capture_completed_at
                .as_deref()
                .is_some_and(|at| seconds_from_rfc3339(at).is_none())
        {
            return Err(invalid_lifecycle());
        }
        self.checkpoints.validate()?;
        self.rotation.validate()?;
        if paused_notice_is_invalid(self.paused_notice.as_deref()) {
            return Err(invalid_lifecycle());
        }
        if self.paused_notice.is_some()
            && !matches!(
                sandbox.status,
                SandboxStatus::Pausing
                    | SandboxStatus::Paused
                    | SandboxStatus::Reviving
                    | SandboxStatus::Rotating
            )
        {
            return Err(invalid_lifecycle());
        }
        if sandbox.status == SandboxStatus::Paused
            && self.checkpoints.latest.is_none()
            && self.home_recovery.is_none()
        {
            return Err(invalid_lifecycle());
        }
        Ok(())
    }

    fn validate_numbered_operation(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if lease.op_id.trim().is_empty()
            || lease.op_id.len() > MAX_LIFECYCLE_OPERATION_ID_BYTES
            || lease.op_id.chars().any(char::is_control)
            || lease.owner_member.trim().is_empty()
            || !(1..=lease.op_fence).contains(&lease.originating_fence())
            || lease.deadline_at_ms <= 0
            || lease.lease_until_ms <= 0
            || self
                .home
                .as_ref()
                .is_none_or(|home| home.released || home.attachment().is_none())
            || (matches!(
                sandbox.status,
                SandboxStatus::Pausing | SandboxStatus::Reviving
            ) && self.home_recovery.is_none())
        {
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

fn paused_notice_is_invalid(notice: Option<&str>) -> bool {
    notice.is_some_and(|notice| {
        notice.trim().is_empty()
            || notice.len() > MAX_PAUSED_NOTICE_BYTES
            || notice.chars().any(char::is_control)
    })
}

const fn invalid_lifecycle() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.lifecycle")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::runtime_update_test_support::native;
    use crate::sandbox::{SandboxHome, TypedFailure};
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
