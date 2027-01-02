use cma_operation_runner::fenced_timeout::create_rollback_completion_rules::{
    create_rollback_completion, CreateRollbackAction, CreateRollbackObservation,
};
use cma_operation_runner::fenced_timeout::Confirmed;

#[test]
fn rollback_wakes_only_after_commit_or_authoritative_replay() {
    use Confirmed::{Applied, Replayed, StaleFence, Superseded};
    use CreateRollbackAction::{Abort, Commit, Finish, ReadTerminal, ReturnError};
    use CreateRollbackObservation::{
        Aborted, Committed, Failed, Preflight, Readback, Staged, Unknown,
    };

    let plan = create_rollback_completion::<u8, u64>;
    assert_eq!(plan(Staged(Ok(Applied(())))), Commit);
    assert_eq!(plan(Staged(Err(17))), Abort(Err(17)));
    assert_eq!(plan(Staged(Ok(Replayed(())))), Abort(Ok(Replayed(()))));
    assert_eq!(plan(Unknown(41)), ReadTerminal(41));
    assert_eq!(plan(Failed(42)), ReturnError(42));
    for (observed, result, wake_outbox) in [
        (Committed, Applied(()), true),
        (Aborted(Replayed(())), Replayed(()), true),
        (Aborted(Superseded), Superseded, false),
        (Preflight(StaleFence), StaleFence, false),
        (Preflight(Replayed(())), Replayed(()), true),
        (Readback(Replayed(())), Replayed(()), true),
        (Readback(Superseded), Superseded, false),
    ] {
        assert_eq!(
            plan(observed),
            Finish {
                result,
                wake_outbox
            }
        );
    }
}
