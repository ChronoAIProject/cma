use cma_operation_runner::fenced_timeout::create_publication_completion_rules::{
    create_publication_completion, CreateCommitAction, CreateCommitObservation,
    CreatePublicationNotice,
};
use cma_operation_runner::fenced_timeout::Confirmed;

#[test]
fn unknown_commit_reads_the_original_receipt_before_clear_or_notify() {
    use CreateCommitAction::{ClearAndConsiderRetry, ClearAndFinish, ReadTerminal, ReturnError};
    use CreateCommitObservation::{Committed, Failed, Readback, Retry, Unknown};

    let plan = create_publication_completion::<u64>;
    assert_eq!(plan(Unknown(41), true, 0), ReadTerminal(41));
    assert_eq!(
        plan(Readback(Confirmed::StaleFence), true, 0),
        ClearAndFinish {
            result: Confirmed::StaleFence,
            notice: CreatePublicationNotice::None,
        }
    );
    assert_eq!(
        plan(Readback(Confirmed::Replayed(())), true, 0),
        ClearAndFinish {
            result: Confirmed::Replayed(()),
            notice: CreatePublicationNotice::SandboxAndAgents,
        }
    );
    assert_eq!(
        plan(Committed, false, 2),
        ClearAndFinish {
            result: Confirmed::Applied(()),
            notice: CreatePublicationNotice::SandboxAgentsAndCommands,
        }
    );
    assert_eq!(
        plan(Committed, false, 0),
        ClearAndFinish {
            result: Confirmed::Applied(()),
            notice: CreatePublicationNotice::Sandbox,
        }
    );
    assert_eq!(
        plan(
            Retry {
                error: 17,
                write_conflict: true
            },
            false,
            2
        ),
        ClearAndConsiderRetry(17)
    );
    assert_eq!(
        plan(
            Retry {
                error: 18,
                write_conflict: false
            },
            false,
            2
        ),
        ReturnError(18)
    );
    assert_eq!(plan(Failed(19), true, 0), ReturnError(19));
}
