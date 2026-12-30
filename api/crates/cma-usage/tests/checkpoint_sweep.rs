use cma_usage::checkpoint_sweep::{
    checkpoint_step, CheckpointConflict, CheckpointConflicts, CheckpointFailure,
};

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
