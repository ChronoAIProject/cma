//! Durable Sandbox metadata for retained Home and numbered operations.

use serde::{Deserialize, Serialize};

use crate::{ids::SandboxCommandId, seconds_from_rfc3339};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::{
    Sandbox, SandboxCheckpointCapture, SandboxCheckpointHistory, SandboxModelError,
    SandboxRotationAccounting, SandboxRuntimeProvisionReservation, SandboxStatus,
};

const MAX_LIFECYCLE_OPERATION_ID_BYTES: usize = 256;
const MAX_PAUSED_NOTICE_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedSandboxControlAdmission {
    pub(super) operation_id: String,
    pub(super) originating_fence: u64,
    pub(super) admitted_at: String,
}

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
    /// Public observation time for the queued control that admitted a numbered operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_control_admission: Option<Box<QueuedSandboxControlAdmission>>,
    /// Hydrated from the store's retirement settlement marker.
    #[serde(skip)]
    pub owner_slot_released: bool,
    /// Hydrated from the store's original image pin for an admitted update.
    #[serde(skip)]
    pub rollback_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_image_origin: Option<super::SandboxRuntimeImageOrigin>,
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
            queued_control_admission: None,
            owner_slot_released: false,
            rollback_image: None,
            runtime_image_origin: None,
            retained_startup_policy: None,
            custom_runtime: None,
            runtime_migration_admission: None,
            unpublished_recovery: None,
            unpublished_recovery_attempted: false,
        }
    }
}

impl Sandbox {
    /// Attach the original queue admission time to the operation the store
    /// applies in the same transaction.
    pub fn record_queued_control_admission(
        &mut self,
        command_id: &SandboxCommandId,
        admitted_at: &str,
    ) -> Result<(), SandboxModelError> {
        let invalid = || SandboxModelError::invalid_value("sandbox.queued_control_admission");
        let lease = self
            .in_flight_operation()
            .filter(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox
                ) && lease.phase == OpExecPhase::Executing
                    && lease.op_id == command_id.as_str()
            })
            .ok_or_else(invalid)?;
        let admitted = seconds_from_rfc3339(admitted_at).ok_or_else(invalid)?;
        if seconds_from_rfc3339(&self.updated_at).is_none_or(|applied| admitted > applied) {
            return Err(invalid());
        }
        if let Some(existing) = self.queued_control_admitted_at() {
            return if existing == admitted_at {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        self.lifecycle.queued_control_admission = Some(Box::new(QueuedSandboxControlAdmission {
            operation_id: lease.op_id.clone(),
            originating_fence: lease.originating_fence(),
            admitted_at: admitted_at.into(),
        }));
        Ok(())
    }

    /// Read only the queued control that started the current operation.
    pub fn queued_control_admitted_at(&self) -> Option<&str> {
        let lease = self.in_flight_operation()?;
        let admission = self.lifecycle.queued_control_admission.as_ref()?;
        (matches!(
            lease.op_kind,
            MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox
        ) && lease.op_id == admission.operation_id
            && lease.originating_fence() == admission.originating_fence)
            .then_some(admission.admitted_at.as_str())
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
                if let Some(retained) = &request.retained_transition {
                    retained.validate_for(sandbox, request)?;
                }
            }
        }
        if let Some(interruption) = &self.interruption {
            interruption.validate()?;
        }
        if self
            .queued_control_admission
            .as_ref()
            .is_some_and(|admission| {
                admission.operation_id.trim().is_empty()
                    || admission.operation_id.len() > MAX_LIFECYCLE_OPERATION_ID_BYTES
                    || admission.operation_id.chars().any(char::is_control)
                    || admission.originating_fence == 0
                    || seconds_from_rfc3339(&admission.admitted_at).is_none()
            })
        {
            return Err(invalid_lifecycle());
        }
        if let Some(capture) = &self.background_checkpoint {
            capture.validate(sandbox)?;
        }
        if let Some(recovery) = &self.home_recovery {
            recovery.validate_for(sandbox)?;
            let operation_allows_home =
                numbered.is_some() || sandbox.status == SandboxStatus::Paused;
            let interrupted_pause = numbered.is_some_and(|lease| {
                lease.op_kind == MajorOpKind::ReviveSandbox && self.interruption.is_some()
            });
            if !operation_allows_home || (recovery.resume_pause.is_some() && !interrupted_pause) {
                return Err(invalid_lifecycle());
            }
        }
        if let Some(home) = &self.home {
            home.validate(&sandbox.id)?;
            if (sandbox.runtime.is_some() && home.attachment().is_none())
                || (home.released
                    && !matches!(
                        sandbox.status,
                        SandboxStatus::Retiring | SandboxStatus::Retired
                    ))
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
