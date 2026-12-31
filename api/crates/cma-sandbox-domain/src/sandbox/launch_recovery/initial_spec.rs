verus! {

pub open spec fn launch_initial_lifecycle_rule<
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
    result: bool,
) -> bool {
    result <==> {
        &&& lifecycle.runtime is Some
        &&& lifecycle.runtime->Some_0.provision_generation == Some(lifecycle.high_water)
        &&& lifecycle.next_authority == 1
        &&& lifecycle.checkpoint_epoch == 0
        &&& lifecycle.rotations == 0
        &&& lifecycle.owner_slot_released == false
        &&& lifecycle.settled_rollback_update == false
        &&& lifecycle.unpublished_recovery_attempted == false
        &&& lifecycle.committed_revive_failure is None
        &&& lifecycle.suspended_runtime is None
        &&& lifecycle.retirement_archive is None
        &&& lifecycle.interruption is None
        &&& lifecycle.home_recovery is None
        &&& lifecycle.home_restore is None
        &&& lifecycle.superseded_homes@.len() == 0
        &&& lifecycle.runtime_provision is None
        &&& lifecycle.failed_provision is None
        &&& lifecycle.checkpoint_capture is None
        &&& lifecycle.background_checkpoint is None
        &&& lifecycle.latest is None
        &&& lifecycle.previous is None
        &&& lifecycle.runtime_update is None
        &&& lifecycle.pending_followup_update is None
        &&& lifecycle.runtime_image_origin is None
        &&& lifecycle.retained_startup_policy is None
        &&& lifecycle.custom_runtime is None
        &&& lifecycle.runtime_migration_admission is None
        &&& lifecycle.unpublished_recovery is None
        &&& lifecycle.checkpoint_capture_completed_at is None
        &&& lifecycle.rotated_at is None
        &&& lifecycle.paused_notice is None
        &&& lifecycle.rollback_image is None
        &&& lifecycle.trigger_machine_image is None
        &&& lifecycle.retired_at is None
        &&& lifecycle.purge_after is None
    }
}

pub open spec fn launch_repair_start_rule<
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
    status: SandboxStatus, failure: &Option<TypedFailure>, reaches: Seq<ServiceId>,
    result: Option<LaunchRuntimeStart>,
) -> bool {
    if super::rules::launch_failure_admission_rule(status, failure, reaches, true) {
        launch_replay_start_rule(lifecycle, result)
    } else {
        result is None
    }
}

pub open spec fn launch_replay_start_rule<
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
    result: Option<LaunchRuntimeStart>,
) -> bool {
    if launch_initial_lifecycle_rule(lifecycle, true) {
        &&& result is Some
        &&& result->Some_0.runtime == lifecycle.runtime->Some_0
        &&& result->Some_0.high_water == lifecycle.high_water
    } else {
        result is None
    }
}

}
