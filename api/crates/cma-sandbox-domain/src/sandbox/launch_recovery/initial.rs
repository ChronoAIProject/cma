use super::rules::launch_failure_is_eligible;
use crate::{runtime_binding::RuntimeBinding, status::SandboxStatus, typed_failure::TypedFailure};
use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("initial_spec.rs");

/// Borrow the lifecycle fields that must still have their initial values.
/// Home and the operation lease may be retained. Their own checks run separately.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialLifecycle<
    'a,
    Archive, Interruption, Recovery, Restore, Superseded, Reservation,
    Failure, Capture, Background, Checkpoint, Update, Followup,
    Origin, Policy, Custom, Migration, Unpublished,
> {
    pub runtime: Option<&'a RuntimeBinding>,
    pub high_water: u64,
    pub next_authority: u64,
    pub checkpoint_epoch: u64,
    pub rotations: u32,
    pub owner_slot_released: bool,
    pub settled_rollback_update: bool,
    pub unpublished_recovery_attempted: bool,
    pub committed_revive_failure: Option<&'a (u64, &'static str)>,
    pub suspended_runtime: Option<&'a RuntimeBinding>,
    pub retirement_archive: Option<&'a Archive>,
    pub interruption: Option<&'a Interruption>,
    pub home_recovery: Option<&'a Recovery>,
    pub home_restore: Option<&'a Restore>,
    pub superseded_homes: &'a [Superseded],
    pub runtime_provision: Option<&'a Reservation>,
    pub failed_provision: Option<&'a Failure>,
    pub checkpoint_capture: Option<&'a Capture>,
    pub background_checkpoint: Option<&'a Background>,
    pub latest: Option<&'a Checkpoint>,
    pub previous: Option<&'a Checkpoint>,
    pub runtime_update: Option<&'a Update>,
    pub pending_followup_update: Option<&'a Followup>,
    pub runtime_image_origin: Option<&'a Origin>,
    pub retained_startup_policy: Option<&'a Policy>,
    pub custom_runtime: Option<&'a Custom>,
    pub runtime_migration_admission: Option<&'a Migration>,
    pub unpublished_recovery: Option<&'a Unpublished>,
    pub checkpoint_capture_completed_at: Option<&'a str>,
    pub rotated_at: Option<&'a str>,
    pub paused_notice: Option<&'a str>,
    pub rollback_image: Option<&'a str>,
    pub trigger_machine_image: Option<&'a str>,
    pub retired_at: Option<&'a str>,
    pub purge_after: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_initial_lifecycle_rule(lifecycle, result)))]
pub fn initial_lifecycle_matches<
    Archive, Interruption, Recovery, Restore, Superseded, Reservation,
    Failure, Capture, Background, Checkpoint, Update, Followup,
    Origin, Policy, Custom, Migration, Unpublished,
>(
    lifecycle: &InitialLifecycle<
        '_,
        Archive, Interruption, Recovery, Restore, Superseded, Reservation,
        Failure, Capture, Background, Checkpoint, Update, Followup,
        Origin, Policy, Custom, Migration, Unpublished,
    >,
) -> bool {
    let Some(runtime) = lifecycle.runtime else {
        return false;
    };
    runtime.provision_generation == Some(lifecycle.high_water)
        && lifecycle.next_authority == 1
        && lifecycle.checkpoint_epoch == 0
        && lifecycle.rotations == 0
        && !lifecycle.owner_slot_released
        && !lifecycle.settled_rollback_update
        && !lifecycle.unpublished_recovery_attempted
        && lifecycle.committed_revive_failure.is_none()
        && lifecycle.suspended_runtime.is_none()
        && lifecycle.retirement_archive.is_none()
        && lifecycle.interruption.is_none()
        && lifecycle.home_recovery.is_none()
        && lifecycle.home_restore.is_none()
        && lifecycle.superseded_homes.is_empty()
        && lifecycle.runtime_provision.is_none()
        && lifecycle.failed_provision.is_none()
        && lifecycle.checkpoint_capture.is_none()
        && lifecycle.background_checkpoint.is_none()
        && lifecycle.latest.is_none()
        && lifecycle.previous.is_none()
        && lifecycle.runtime_update.is_none()
        && lifecycle.pending_followup_update.is_none()
        && lifecycle.runtime_image_origin.is_none()
        && lifecycle.retained_startup_policy.is_none()
        && lifecycle.custom_runtime.is_none()
        && lifecycle.runtime_migration_admission.is_none()
        && lifecycle.unpublished_recovery.is_none()
        && lifecycle.checkpoint_capture_completed_at.is_none()
        && lifecycle.rotated_at.is_none()
        && lifecycle.paused_notice.is_none()
        && lifecycle.rollback_image.is_none()
        && lifecycle.trigger_machine_image.is_none()
        && lifecycle.retired_at.is_none()
        && lifecycle.purge_after.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchRuntimeStart<'a> {
    pub runtime: &'a RuntimeBinding,
    pub high_water: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<
    'a,
    Archive, Interruption, Recovery, Restore, Superseded, Reservation,
    Failure, Capture, Background, Checkpoint, Update, Followup,
    Origin, Policy, Custom, Migration, Unpublished,
> InitialLifecycle<
    'a,
    Archive, Interruption, Recovery, Restore, Superseded, Reservation,
    Failure, Capture, Background, Checkpoint, Update, Followup,
    Origin, Policy, Custom, Migration, Unpublished,
> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_start_rule(self, status, failure, reaches@, result)))]
    pub fn begin_repair(
        &self,
        status: SandboxStatus,
        failure: &Option<TypedFailure>,
        reaches: &[ServiceId],
    ) -> Option<LaunchRuntimeStart<'a>> {
        if !launch_failure_is_eligible(status, failure, reaches) {
            return None;
        }
        self.begin_replay()
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_replay_start_rule(self, result)))]
    pub fn begin_replay(&self) -> Option<LaunchRuntimeStart<'a>> {
        if !initial_lifecycle_matches(self) {
            return None;
        }
        Some(LaunchRuntimeStart { runtime: self.runtime?, high_water: self.high_water })
    }
}
