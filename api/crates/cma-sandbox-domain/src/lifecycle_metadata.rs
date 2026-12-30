//! Durable Sandbox metadata for retained Home and numbered operations.

use cma_sandbox_contract::home_snapshot_job::HomeSnapshotJobPolicy;
use cma_sandbox_contract::native_pool::CleanupRequest;
use cma_types::{seconds_from_rfc3339, SandboxId};
use serde::{Deserialize, Serialize};

use crate::background_checkpoint_records::{
    BackgroundCheckpointSource, SandboxBackgroundCheckpoint,
};
use crate::checkpoint::SandboxCheckpointHistory;
use crate::checkpoint_capture_records::SandboxCheckpointCapture;
use crate::failed_provision_record::SandboxFailedRuntimeProvision;
use crate::home::SandboxHome;
use crate::home_recovery_records::{HomeRecoverySource, SandboxHomeRecovery};
use crate::home_restore_records::{SandboxHomeRestore, SandboxSupersededHome};
use crate::interruption::SandboxInterruption;
use crate::lease::{ActiveOpLease, MajorOpKind};
use crate::lifecycle::PendingFollowupUpdate;
use crate::retained_runtime_migration::{
    RuntimeMigrationAdmissionBasis, SandboxCustomRuntimeState, SandboxRuntimeImageOrigin,
};
use crate::retained_runtime_records::{RetainedRuntimePolicyBinding, RetainedRuntimeTransition};
use crate::retirement_archive_record::RetirementArchiveRequirement;
use crate::rotation_records::SandboxRotationAccounting;
use crate::runtime_binding::RuntimeBinding;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;
use crate::runtime_update_records::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};
use crate::status::SandboxStatus;
use crate::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryState, UnpublishedRecoverySource,
};
use crate::SandboxModelError;

/// Access the current Sandbox fields and its aggregate-specific validations in original order.
pub trait LifecycleMetadataSource<Request>:
    BackgroundCheckpointSource<Request> + HomeRecoverySource<Request> + UnpublishedRecoverySource
{
    fn metadata_id(&self) -> &SandboxId;
    fn metadata_status(&self) -> SandboxStatus;
    fn metadata_runtime(&self) -> Option<&RuntimeBinding>;
    fn metadata_in_flight_operation(&self) -> Option<&ActiveOpLease>;
    fn validate_home_restore(&self) -> Result<(), SandboxModelError>;
    fn validate_retirement_archive(&self) -> Result<(), SandboxModelError>;
    fn validate_runtime_image_origin(&self) -> Result<(), SandboxModelError>;
    fn validate_custom_runtime(&self) -> Result<(), SandboxModelError>;
    fn validate_suspended_runtime(&self) -> Result<(), SandboxModelError>;
    fn validate_failed_provision(
        &self,
        failed: &SandboxFailedRuntimeProvision,
    ) -> Result<(), SandboxModelError>;
    fn validate_retained_transition(
        &self,
        retained: &RetainedRuntimeTransition,
        request: &SandboxRuntimeUpdateRequest,
    ) -> Result<(), SandboxModelError>;
}

const MAX_LIFECYCLE_OPERATION_ID_BYTES: usize = 256;
const MAX_PAUSED_NOTICE_BYTES: usize = 512;

/// All durable lifecycle data that is not part of runtime or credential authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxLifecycleMetadata<Request> {
    pub next_authority: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_archive: Option<RetirementArchiveRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<SandboxInterruption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Box<SandboxHome<Request>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_recovery: Option<Box<SandboxHomeRecovery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_restore: Option<Box<SandboxHomeRestore>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_homes: Vec<SandboxSupersededHome<Request>>,
    #[serde(default)]
    pub runtime_generation_high_water: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_provision: Option<SandboxRuntimeProvisionReservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_provision: Option<Box<SandboxFailedRuntimeProvision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_runtime: Option<Box<RuntimeBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_capture: Option<SandboxCheckpointCapture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_checkpoint: Option<Box<SandboxBackgroundCheckpoint<Request>>>,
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
    pub runtime_update: Option<SandboxRuntimeUpdateState>,
    /// Hydrated from the store's canonical lifecycle metadata on reads.
    #[serde(skip)]
    pub pending_followup_update: Option<PendingFollowupUpdate>,
    /// Hydrated from the store's retained operation lease on reads.
    #[serde(skip)]
    pub op_lease: Option<ActiveOpLease>,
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
    pub runtime_image_origin: Option<SandboxRuntimeImageOrigin>,
    /// The Machine release selected at Launch admission, outside the immutable Trigger profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_machine_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_startup_policy: Option<Box<RetainedRuntimePolicyBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_runtime: Option<Box<SandboxCustomRuntimeState<Request>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_migration_admission: Option<Box<RuntimeMigrationAdmissionBasis<Request>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished_recovery: Option<Box<SandboxUnpublishedRecoveryState>>,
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

impl<Request> Default for SandboxLifecycleMetadata<Request> {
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

impl<Request: HomeSnapshotJobPolicy + CleanupRequest + Clone> SandboxLifecycleMetadata<Request> {
    // formal: open — Prove the stored lifecycle obligations in their original validation order.
    pub fn validate(
        &self,
        sandbox: &impl LifecycleMetadataSource<Request>,
    ) -> Result<(), SandboxModelError> {
        let numbered = sandbox.metadata_in_flight_operation().filter(|lease| {
            matches!(
                lease.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
        });
        if matches!(
            sandbox.metadata_status(),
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
            sandbox.validate_failed_provision(failed)?;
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
                if request.failed_at.is_some()
                    && sandbox.metadata_status() == SandboxStatus::Rotating
                {
                    return Err(invalid_lifecycle());
                }
                if let Some(retained) = &request.retained_transition {
                    sandbox.validate_retained_transition(retained, request)?;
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
                numbered.is_some() || sandbox.metadata_status() == SandboxStatus::Paused;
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
            home.validate(sandbox.metadata_id())?;
            let released_allowed = matches!(
                sandbox.metadata_status(),
                SandboxStatus::Retiring | SandboxStatus::Retired
            ) || (sandbox.metadata_status() == SandboxStatus::Failed
                && sandbox.metadata_runtime().is_none()
                && home.receipt.is_none()
                && home.native_pool.is_none());
            if (sandbox.metadata_runtime().is_some() && home.attachment().is_none())
                || (home.released && !released_allowed)
                || (sandbox.metadata_status() == SandboxStatus::Retired && !home.released)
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
                sandbox.metadata_status(),
                SandboxStatus::Pausing
                    | SandboxStatus::Paused
                    | SandboxStatus::Reviving
                    | SandboxStatus::Rotating
            )
        {
            return Err(invalid_lifecycle());
        }
        if sandbox.metadata_status() == SandboxStatus::Paused
            && self.checkpoints.latest.is_none()
            && self.home_recovery.is_none()
        {
            return Err(invalid_lifecycle());
        }
        Ok(())
    }

    // formal: open — Prove lease authority, timestamp, retained Home and recovery requirements.
    fn validate_numbered_operation(
        &self,
        sandbox: &impl LifecycleMetadataSource<Request>,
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
                sandbox.metadata_status(),
                SandboxStatus::Pausing | SandboxStatus::Reviving
            ) && self.home_recovery.is_none())
        {
            return Err(invalid_lifecycle());
        }
        Ok(())
    }

    // formal: open — Prove the exact cleared fields and preserved rest of the lifecycle state.
    pub fn cancel_operation(&mut self) {
        self.failed_provision = None;
        self.unpublished_recovery = None;
        self.unpublished_recovery_attempted = false;
        self.home_recovery = None;
        self.runtime_provision = None;
        self.paused_notice = None;
    }
}

// formal: open — Prove optional notice text, byte bound and Unicode control refusal.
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

impl<Request: HomeSnapshotJobPolicy + CleanupRequest + Clone> SandboxLifecycleMetadata<Request> {
    // formal: open — Prove exact retained Home and source generation before returning recovery evidence.
    pub fn select_home_recovery(
        &self,
    ) -> Result<Option<Box<SandboxHomeRecovery>>, SandboxModelError> {
        let Some(home) = &self.home else {
            return Ok(None);
        };
        let attachment = home.attachment().ok_or_else(invalid_home_recovery)?;
        if self.runtime_generation_high_water == 0 {
            return Err(invalid_home_recovery());
        }
        Ok(Some(Box::new(SandboxHomeRecovery {
            home_identity: attachment.identity().map_err(|_| invalid_home_recovery())?,
            // An unlaunched Revive can reserve a generation without replacing
            // the stopped provider member that still owns the home.
            source_generation: self
                .suspended_runtime
                .as_ref()
                .and_then(|binding| binding.provision_generation)
                .unwrap_or(self.runtime_generation_high_water),
            resume_pause: None,
        })))
    }
}

fn invalid_home_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}
