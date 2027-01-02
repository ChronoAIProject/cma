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
