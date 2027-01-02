use cma_usage::checkpoint_sweep::{
    checkpoint_attempt_plan, checkpoint_commit_plan, checkpoint_exhausted, checkpoint_step,
    skip_periodic_checkpoint, CheckpointAbort, CheckpointAttempt, CheckpointAttemptPlan,
    CheckpointCommit, CheckpointCommitPlan, CheckpointConflict, CheckpointConflicts,
    CheckpointFailure,
};

#[test]
fn only_a_covered_active_owner_skips_the_periodic_checkpoint() {
    for (status, expiry, now, expected) in [
        (Some("active"), Some(11), 10, true),
        (Some("active"), Some(10), 10, false),
        (Some("active"), Some(9), 10, false),
        (Some("active"), None, 10, false),
        (Some("paused"), Some(11), 10, false),
        (Some("Active"), Some(11), 10, false),
        (None, Some(11), 10, false),
        (Some("active"), Some(u64::MAX), u64::MAX, false),
    ] {
        assert_eq!(skip_periodic_checkpoint(status, expiry, now), expected);
    }
}

#[test]
fn only_conflicts_advance_the_scan() {
    let mut counts = CheckpointConflicts::default();
    for cause in [
        CheckpointConflict::IdentityMismatch,
        CheckpointConflict::AttemptsExhausted,
        CheckpointConflict::StateWriteMiss,
        CheckpointConflict::IdentityMismatch,
    ] {
        assert_eq!(
            checkpoint_step::<&str>(&mut counts, Err(CheckpointFailure::Conflict(cause))),
            Ok(())
        );
    }
    assert_eq!(checkpoint_step::<&str>(&mut counts, Ok(())), Ok(()));
    assert_eq!(
        checkpoint_step(&mut counts, Err(CheckpointFailure::Stop("unavailable"))),
        Err("unavailable")
    );
    assert_eq!(
        counts,
        CheckpointConflicts {
            attempts_exhausted: 1,
            identity_mismatch: 2,
            state_write_miss: 1,
        }
    );

    counts.attempts_exhausted = u64::MAX;
    assert_eq!(
        checkpoint_step::<&str>(
            &mut counts,
            Err(CheckpointFailure::Conflict(
                CheckpointConflict::AttemptsExhausted
            ))
        ),
        Ok(())
    );
    assert_eq!(counts.attempts_exhausted, u64::MAX);
}

#[test]
fn checkpoint_attempt_keeps_the_transaction_plan() {
    type Attempt = CheckpointAttempt<&'static str, u8, u8>;
    for outcome in ["unchanged", "superseded"] {
        assert_eq!(
            checkpoint_attempt_plan(Attempt::ReadOnly(outcome)),
            CheckpointAttemptPlan::Abort(CheckpointAbort::Return(outcome))
        );
    }
    assert_eq!(
        checkpoint_attempt_plan(Attempt::Recorded("recorded")),
        CheckpointAttemptPlan::Commit("recorded")
    );
    assert_eq!(
        checkpoint_attempt_plan(Attempt::TransientDriver),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Retry)
    );
    assert_eq!(
        checkpoint_attempt_plan(Attempt::Driver(23)),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Driver(23))
    );
    assert_eq!(
        checkpoint_attempt_plan(Attempt::Domain(31)),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Domain(31))
    );
    for cause in [
        CheckpointConflict::StateWriteMiss,
        CheckpointConflict::IdentityMismatch,
    ] {
        assert_eq!(
            checkpoint_attempt_plan(Attempt::Conflict(cause)),
            CheckpointAttemptPlan::Abort(CheckpointAbort::Conflict(cause))
        );
    }
}

#[test]
fn checkpoint_commit_keeps_the_driver_outcome() {
    assert_eq!(
        checkpoint_commit_plan(CheckpointCommit::Unknown(23)),
        CheckpointCommitPlan::Stop(23)
    );
    assert_eq!(
        checkpoint_commit_plan(CheckpointCommit::Failed(31)),
        CheckpointCommitPlan::Stop(31)
    );
    assert_eq!(
        checkpoint_commit_plan::<u8>(CheckpointCommit::Retry),
        CheckpointCommitPlan::Retry
    );
    assert_eq!(
        checkpoint_commit_plan::<u8>(CheckpointCommit::Committed),
        CheckpointCommitPlan::Return
    );
}

#[test]
fn checkpoint_exhaustion_has_its_own_cause() {
    assert_eq!(
        checkpoint_exhausted::<u8>(),
        CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)
    );
}

#[test]
fn same_live_source_uses_its_actual_generation() {
    use cma_usage::checkpoint_authority_rules::{
        checkpoint_authority, CheckpointAuthorityPlan, UsageCheckpointAuthority,
    };

    let live = UsageCheckpointAuthority {
        sandbox_id: "sandbox".into(),
        owner: "owner".into(),
        created_at: "created".into(),
        retired: false,
        generation: Some(7),
        operation: Some(("operation".into(), 14)),
    };
    let mut different = live.clone();
    different.operation = Some(("operation".into(), 15));
    assert!(matches!(
        checkpoint_authority(Some(&live), Some(&live)),
        CheckpointAuthorityPlan::FenceGeneration(7)
    ));
    assert!(matches!(
        checkpoint_authority(Some(&live), Some(&different)),
        CheckpointAuthorityPlan::Superseded
    ));
    assert!(matches!(
        checkpoint_authority(Some(&live), None),
        CheckpointAuthorityPlan::Superseded
    ));
    assert!(matches!(
        checkpoint_authority(None, None),
        CheckpointAuthorityPlan::Unchanged
    ));
    let retired = UsageCheckpointAuthority {
        retired: true,
        ..live
    };
    assert!(matches!(
        checkpoint_authority(Some(&retired), Some(&retired)),
        CheckpointAuthorityPlan::ObserveUnfenced
    ));
}

#[test]
fn checkpoint_conflict_is_public_conflict() {
    use cma_usage::checkpoint_sweep::checkpoint_public_error;

    assert_eq!(checkpoint_public_error(CheckpointFailure::Stop(23), 91), 23);
    for conflict in [
        CheckpointConflict::AttemptsExhausted,
        CheckpointConflict::IdentityMismatch,
        CheckpointConflict::StateWriteMiss,
    ] {
        assert_eq!(
            checkpoint_public_error(CheckpointFailure::Conflict(conflict), 91),
            91
        );
    }
}

#[test]
fn only_superseded_observations_return_conflict() {
    use cma_usage::checkpoint_sweep::{checkpoint_observed_result, CheckpointOutcome};

    assert_eq!(
        checkpoint_observed_result(&CheckpointOutcome::Recorded(23), 91),
        Ok(())
    );
    assert_eq!(
        checkpoint_observed_result(&CheckpointOutcome::<u64>::Unchanged, 91),
        Ok(())
    );
    assert_eq!(
        checkpoint_observed_result(&CheckpointOutcome::<u64>::Superseded, 91),
        Err(91)
    );
}

#[cfg(feature = "reporting")]
#[test]
fn checkpoint_capture_precedes_funded() {
    use cma_usage::usage_store_rules::{usage_checkpoint_mode, UsageRecordMode::*};

    assert!(matches!(
        usage_checkpoint_mode(true, true),
        CaptureCheckpoint
    ));
    assert!(matches!(
        usage_checkpoint_mode(true, false),
        CaptureCheckpoint
    ));
    assert!(matches!(
        usage_checkpoint_mode(false, true),
        FundedCheckpoint
    ));
    assert!(matches!(usage_checkpoint_mode(false, false), Checkpoint));
}

#[test]
fn only_recorded_checkpoint_is_a_write() {
    use cma_usage::checkpoint_sweep::{checkpoint_success, CheckpointOutcome};

    assert_eq!(
        checkpoint_success::<u64, u64, u64>(CheckpointOutcome::Recorded(23)),
        CheckpointAttempt::Recorded(CheckpointOutcome::Recorded(23))
    );
    for outcome in [CheckpointOutcome::Unchanged, CheckpointOutcome::Superseded] {
        let attempt = checkpoint_success::<u64, u64, u64>(outcome);
        assert!(matches!(attempt, CheckpointAttempt::ReadOnly(_)));
    }
}

#[test]
fn any_checkpoint_conflict_is_reported() {
    use cma_usage::checkpoint_sweep::checkpoint_report;

    assert!(!checkpoint_report(&CheckpointConflicts::default()));
    for counts in [
        CheckpointConflicts {
            attempts_exhausted: 1,
            ..CheckpointConflicts::default()
        },
        CheckpointConflicts {
            identity_mismatch: 1,
            ..CheckpointConflicts::default()
        },
        CheckpointConflicts {
            state_write_miss: 1,
            ..CheckpointConflicts::default()
        },
    ] {
        assert!(checkpoint_report(&counts));
    }
}

#[cfg(feature = "reporting")]
#[test]
fn checkpoint_commit_observation_preserves_mongodb_result() {
    use cma_kit_mongo::transactions::CommitResolution;
    use cma_usage::sandbox_usage_checkpoint::checkpoint_commit_observation;
    use mongodb::error::Error;

    assert!(matches!(
        checkpoint_commit_observation(CommitResolution::Committed),
        CheckpointCommit::Committed
    ));
    assert!(matches!(
        checkpoint_commit_observation(CommitResolution::Retry(Error::custom(2u64))),
        CheckpointCommit::Retry
    ));
    assert!(matches!(
        checkpoint_commit_observation(CommitResolution::Unknown(Error::custom(3u64))),
        CheckpointCommit::Unknown(error) if error.get_custom::<u64>() == Some(&3)
    ));
    assert!(matches!(
        checkpoint_commit_observation(CommitResolution::Failed(Error::custom(4u64))),
        CheckpointCommit::Failed(error) if error.get_custom::<u64>() == Some(&4)
    ));
}
