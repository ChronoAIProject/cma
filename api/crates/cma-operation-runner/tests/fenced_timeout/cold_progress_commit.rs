use cma_operation_runner::fenced_timeout::cold_progress_commit_rules::{
    cold_progress_commit, ColdProgressAction, ColdProgressCommit, ColdProgressObservation,
};

#[test]
fn cold_progress_does_not_retry_unresolved_commit_or_refused_writes() {
    use ColdProgressAction as Action;
    use ColdProgressObservation as Observation;

    let settle = cold_progress_commit::<u8, u64, u16>;
    let start_failure = Observation::StartFailed {
        error: 41,
        transient: true,
    };
    assert_eq!(settle(1, 3, start_failure), Action::Retry);
    assert_eq!(
        settle(
            usize::MAX,
            usize::MAX,
            Observation::StartFailed {
                error: 41,
                transient: true,
            },
        ),
        Action::DriverError(41)
    );
    for (attempt, transient, expected) in [
        (1, true, Action::AbortThenRetry),
        (2, true, Action::AbortThenReturn(73)),
        (1, false, Action::AbortThenReturn(73)),
    ] {
        assert_eq!(
            settle(
                attempt,
                3,
                Observation::DriverFailed {
                    error: 73,
                    transient,
                },
            ),
            expected,
        );
    }

    assert_eq!(settle(0, 3, Observation::Applied), Action::Commit);
    assert_eq!(
        settle(0, 3, Observation::Refused(2)),
        Action::AbortRefusal(Ok(2))
    );
    assert_eq!(
        settle(0, 3, Observation::DomainFailed(19)),
        Action::AbortRefusal(Err(19))
    );
    for (attempt, reply, expected) in [
        (0, ColdProgressCommit::Retry, Action::Retry),
        (2, ColdProgressCommit::Retry, Action::CommitUnresolved),
        (0, ColdProgressCommit::Unresolved, Action::CommitUnresolved),
        (2, ColdProgressCommit::Committed, Action::Applied),
    ] {
        assert_eq!(settle(attempt, 3, Observation::Commit(reply)), expected);
    }
}
