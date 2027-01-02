use cma_core_store::operation_rules::control_history_rules::*;
use cma_kit_mongo::guarded::TransitionOutcome::{Applied, StaleFence, Superseded};

#[test]
fn requires_each_exact_decoded_log_and_segmented_confirmation() {
    let expected = 4u64;
    let wrong = 5u64;
    let compare = <u64 as PartialEq>::eq;
    assert_eq!(
        control_history_step(ControlHistoryObservation::Segmented(None), compare),
        ControlHistoryAction::ReadSegmented
    );
    assert_eq!(
        control_history_step(ControlHistoryObservation::Segmented(Some(false)), compare),
        ControlHistoryAction::Absent
    );
    assert_eq!(
        control_history_step(
            ControlHistoryObservation::Legacy {
                expected: Some(&expected),
                read: None,
            },
            compare
        ),
        ControlHistoryAction::ReadLegacy(&expected)
    );
    assert_eq!(
        control_history_step(
            ControlHistoryObservation::Legacy {
                expected: Some(&expected),
                read: Some(Some(&expected)),
            },
            compare
        ),
        ControlHistoryAction::NextLegacy
    );
    for read in [Some(None), Some(Some(&wrong))] {
        assert_eq!(
            control_history_step(
                ControlHistoryObservation::Legacy {
                    expected: Some(&expected),
                    read,
                },
                compare
            ),
            ControlHistoryAction::Absent
        );
    }
    assert_eq!(
        control_history_step(
            ControlHistoryObservation::Legacy {
                expected: None,
                read: None,
            },
            compare
        ),
        ControlHistoryAction::Confirmed
    );
}

#[test]
fn unknown_delete_commit_requires_its_exact_history_and_timestamp() {
    use DeleteCommitAction as Action;
    use DeleteCommitObservation as Seen;
    assert_eq!(
        delete_commit_action::<u8, u8, u8, u64>(Seen::Unknown {
            history: 6,
            error: 9,
            operation_time: Some(19),
        }),
        Action::ReadSnapshot {
            history: 6,
            operation_time: 19
        }
    );
    assert_eq!(
        delete_commit_action::<u8, u8, u8, u64>(Seen::Unknown {
            history: 6,
            error: 9,
            operation_time: None,
        }),
        Action::MissingOperationTime(9)
    );
    assert_eq!(
        delete_commit_action::<u8, u8, u8, u64>(Seen::Readback(false)),
        Action::Unconfirmed
    );
    assert_eq!(
        delete_commit_action::<u8, u8, u8, u64>(Seen::Readback(true)),
        Action::Applied
    );
    assert_eq!(
        delete_commit_action::<u8, u8, u8, u64>(Seen::Unchanged(4)),
        Action::Unchanged(4)
    );
}

#[test]
fn only_fences_applied_delete_with_exact_history() {
    let decide = delete_write_action::<u8, u8, u8>;
    assert_eq!(
        decide(Ok((Applied, Some(9)))),
        DeleteWriteAction::FenceEffect(9)
    );
    assert_eq!(
        decide(Ok((Applied, None))),
        DeleteWriteAction::SequenceConflict
    );
    for rejected in [StaleFence, Superseded] {
        assert_eq!(
            decide(Ok((rejected, None))),
            DeleteWriteAction::Unchanged(rejected)
        );
        assert_eq!(
            decide(Ok((rejected, Some(9)))),
            DeleteWriteAction::SequenceConflict
        );
    }
    assert_eq!(
        decide(Err(DeleteWriteFailure::Domain(6))),
        DeleteWriteAction::Domain(6)
    );
    assert_eq!(
        decide(Err(DeleteWriteFailure::Driver(7))),
        DeleteWriteAction::Driver(7)
    );
}
