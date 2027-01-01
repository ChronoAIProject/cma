//! Durable Sandbox metadata for retained Home and numbered operations.

use cma_sandbox_contract::home_snapshot_job::HomeSnapshotJobPolicy;
use cma_sandbox_contract::native_pool::CleanupRequest;
use cma_types::SandboxId;
use serde::{Deserialize, Serialize};

use crate::agent::lifecycle::{counter_unset, flag_unset};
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
use crate::lease::ActiveOpLease;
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

pub mod rules;
use rules::{
    check_numbered_lifecycle, clear_cancelled_operation, home_recovery_context_is_invalid,
    lifecycle_numbered_lease, released_home_is_allowed, retained_home_custody_is_invalid,
    select_home_recovery_source, validate_lifecycle_order, validate_lifecycle_retained_records,
    validate_lifecycle_sources, validate_lifecycle_tail, validate_retained_recovery_checks,
    validate_retained_update, LifecycleValidationTail, NumberedLifecycleHome,
    RetainedUpdateRequest,
};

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

// formal: core — Pass the stored epoch. | agent::lifecycle::counter_unset
fn checkpoint_epoch_is_unreserved(epoch: &u64) -> bool {
    counter_unset(epoch)
}

// formal: core — Pass the stored flag. | agent::lifecycle::flag_unset
fn recovery_not_attempted(attempted: &bool) -> bool {
    flag_unset(attempted)
}

impl<Request> Default for SandboxLifecycleMetadata<Request> {
    // formal: no decision — Start at authority 1 without any retained operation or Home.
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
    // formal: core — Pass the original lifecycle stages to their checked first-error order. | lifecycle_metadata::rules::validate_lifecycle_order
    pub fn validate(
        &self,
        sandbox: &impl LifecycleMetadataSource<Request>,
    ) -> Result<(), SandboxModelError> {
        let numbered = lifecycle_numbered_lease(sandbox.metadata_in_flight_operation());
        validate_lifecycle_order(
            sandbox.metadata_status(),
            numbered,
            |lease| self.validate_numbered_operation(sandbox, lease),
            || {
                validate_lifecycle_sources(
                    || sandbox.validate_home_restore(),
                    || sandbox.validate_retirement_archive(),
                    || sandbox.validate_runtime_image_origin(),
                    || sandbox.validate_custom_runtime(),
                    || sandbox.validate_suspended_runtime(),
                )
            },
            || {
                validate_retained_recovery_checks(
                    self.failed_provision.as_deref(),
                    |failed| sandbox.validate_failed_provision(failed),
                    self.unpublished_recovery.as_deref(),
                    |recovery| recovery.validate_for(sandbox),
                    self.unpublished_recovery_attempted,
                    numbered.map(|lease| lease.op_kind),
                )
            },
            self.runtime_update.as_ref(),
            |update| {
                validate_retained_update(
                    update,
                    SandboxRuntimeUpdateState::validate,
                    update
                        .request
                        .as_ref()
                        .map(|request| RetainedUpdateRequest {
                            request,
                            failed_at: request.failed_at.as_deref(),
                            transition: request.retained_transition.as_deref(),
                        }),
                    || sandbox.metadata_status(),
                    |transition, request| sandbox.validate_retained_transition(transition, request),
                )
            },
            || {
                validate_lifecycle_retained_records(
                    self.interruption.as_ref(),
                    SandboxInterruption::validate,
                    self.background_checkpoint.as_deref(),
                    |capture| capture.validate(sandbox),
                    self.home_recovery.as_deref(),
                    |recovery| {
                        recovery.validate_for(sandbox)?;
                        if home_recovery_context_is_invalid(
                            numbered.map(|lease| lease.op_kind),
                            self.interruption.is_some(),
                            self.unpublished_recovery.is_some(),
                            self.unpublished_recovery_attempted,
                            recovery.resume_pause.is_some(),
                            || sandbox.metadata_status(),
                        ) {
                            return Err(invalid_lifecycle());
                        }
                        Ok(())
                    },
                )
            },
            || {
                validate_lifecycle_tail(
                    self.home.as_deref(),
                    |home| {
                        home.validate(sandbox.metadata_id())?;
                        let released_allowed = released_home_is_allowed(
                            sandbox.metadata_status(),
                            home.receipt.is_some(),
                            home.native_pool.is_some(),
                            || sandbox.metadata_status(),
                            || sandbox.metadata_runtime().is_none(),
                        );
                        if retained_home_custody_is_invalid(
                            sandbox.metadata_runtime().is_some(),
                            home.released,
                            released_allowed,
                            || home.attachment().is_none(),
                            || sandbox.metadata_status(),
                        ) {
                            return Err(invalid_lifecycle());
                        }
                        Ok(())
                    },
                    LifecycleValidationTail {
                        next_authority: self.next_authority,
                        completed_at: self.checkpoint_capture_completed_at.as_deref(),
                        notice: self.paused_notice.as_deref(),
                        has_checkpoint: self.checkpoints.latest.is_some(),
                        has_recovery: self.home_recovery.is_some(),
                    },
                    || self.checkpoints.validate(),
                    || self.rotation.validate(),
                    || sandbox.metadata_status(),
                    || sandbox.metadata_status(),
                )
            },
        )
    }

    // formal: core — Use the retained lease, Home fields, recovery presence and lazy Sandbox status. | lifecycle_metadata::rules::check_numbered_lifecycle
    fn validate_numbered_operation(
        &self,
        sandbox: &impl LifecycleMetadataSource<Request>,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        let home = self.home.as_ref().map(|home| NumberedLifecycleHome {
            released: home.released,
            has_receipt: home.receipt.is_some(),
        });
        check_numbered_lifecycle(lease.observe(), home, self.home_recovery.is_some(), || {
            sandbox.metadata_status()
        })
    }

    // formal: core — Clear only the six operation fields supplied to the rule. | lifecycle_metadata::rules::clear_cancelled_operation
    pub fn cancel_operation(&mut self) {
        clear_cancelled_operation(
            &mut self.failed_provision,
            &mut self.unpublished_recovery,
            &mut self.unpublished_recovery_attempted,
            &mut self.home_recovery,
            &mut self.runtime_provision,
            &mut self.paused_notice,
        );
    }
}

// formal: no decision — Name the refused field.
const fn invalid_lifecycle() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.lifecycle")
}

impl<Request: HomeSnapshotJobPolicy + CleanupRequest + Clone> SandboxLifecycleMetadata<Request> {
    // formal: core — Pass the actual retained attachment and generations to the source rule, then build fresh recovery evidence. | lifecycle_metadata::rules::select_home_recovery_source
    pub fn select_home_recovery(
        &self,
    ) -> Result<Option<Box<SandboxHomeRecovery>>, SandboxModelError> {
        let attachment = self.home.as_ref().map(|home| home.attachment());
        // An unlaunched Revive can reserve a generation without replacing
        // the stopped provider member that still owns the home.
        let suspended_generation = self
            .suspended_runtime
            .as_ref()
            .and_then(|binding| binding.provision_generation);
        let source = select_home_recovery_source(
            attachment,
            self.runtime_generation_high_water,
            suspended_generation,
            |attachment| attachment.identity().ok(),
        )?;
        Ok(source.map(|(home_identity, source_generation)| {
            Box::new(SandboxHomeRecovery {
                home_identity,
                source_generation,
                resume_pause: None,
            })
        }))
    }
}
