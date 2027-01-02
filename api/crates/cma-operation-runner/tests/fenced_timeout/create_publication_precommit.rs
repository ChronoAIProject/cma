use cma_operation_runner::fenced_timeout::create_publication_precommit_rules::{
    create_publication_precommit, CreatePrecommitAction, CreatePrecommitObservation,
    CreateStagingRefusal,
};
use cma_operation_runner::fenced_timeout::Confirmed;

#[test]
fn a_refused_publication_clears_or_retries_only_after_acknowledged_abort() {
    use CreatePrecommitAction::*;
    use CreatePrecommitObservation::{Aborted, Staged, StartFailed};
    use CreateStagingRefusal::{OtherError, Roster, Terminal, WriteConflict};

    let plan = create_publication_precommit::<u8>;
    assert_eq!(plan(Staged(Ok(Confirmed::Applied(())))), Commit);
    assert_eq!(
        plan(Staged(Ok(Confirmed::Replayed(())))),
        Abort(Terminal(Confirmed::Replayed(())))
    );
    assert_eq!(plan(Staged(Err(Roster(41)))), Abort(Roster(41)));
    assert_eq!(
        plan(StartFailed {
            error: 42,
            aborted: true
        }),
        ClearAndConsiderRetry(42)
    );
    assert_eq!(
        plan(StartFailed {
            error: 42,
            aborted: false
        }),
        ReturnError(42)
    );
    assert_eq!(
        plan(Aborted {
            refusal: WriteConflict(43),
            confirmed: true
        }),
        ClearAndConsiderRetry(43)
    );
    assert_eq!(
        plan(Aborted {
            refusal: WriteConflict(43),
            confirmed: false
        }),
        ReturnError(43)
    );
    assert_eq!(
        plan(Aborted {
            refusal: Roster(44),
            confirmed: true
        }),
        ClearAndReportRoster(44)
    );
    assert_eq!(
        plan(Aborted {
            refusal: Roster(44),
            confirmed: false
        }),
        UnconfirmedRosterAbort
    );
    assert_eq!(
        plan(Aborted {
            refusal: OtherError(45),
            confirmed: false
        }),
        UnconfirmedAbort
    );
    assert_eq!(
        plan(Aborted {
            refusal: OtherError(45),
            confirmed: true
        }),
        ClearAndReturn(Err(45))
    );
    assert_eq!(
        plan(Aborted {
            refusal: Terminal(Confirmed::StaleFence),
            confirmed: true
        }),
        ClearAndReturn(Ok(Confirmed::StaleFence))
    );
}
