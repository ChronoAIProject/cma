use cma_core_store::agent_capacity_recovery::{
    current_result::{
        current_result_action, current_result_publication_matches, CurrentResultAction,
        ResultPosition,
    },
    result_rules::ResultPhase,
};

#[test]
fn later_result_requires_completed_work_and_both_coordinates() {
    let retained = ResultPosition {
        revision: 7,
        sequence: 40,
    };
    let output = ResultPosition {
        sequence: 41,
        ..retained
    };
    for phase in [
        ResultPhase::Admitted,
        ResultPhase::Attaching,
        ResultPhase::Completed,
        ResultPhase::Superseded,
    ] {
        assert!(matches!(
            current_result_action(retained, retained, phase),
            CurrentResultAction::CheckRetainedAgent
        ));
    }
    for phase in [
        ResultPhase::Admitted,
        ResultPhase::Attaching,
        ResultPhase::Superseded,
    ] {
        assert!(matches!(
            current_result_action(retained, output, phase),
            CurrentResultAction::Refuse
        ));
    }
    for later in [
        output,
        ResultPosition {
            revision: 8,
            ..retained
        },
    ] {
        assert!(matches!(
            current_result_action(retained, later, ResultPhase::Completed),
            CurrentResultAction::ReadCurrentPublication
        ));
    }
    for backwards in [
        ResultPosition {
            revision: 6,
            sequence: 41,
        },
        ResultPosition {
            revision: 8,
            sequence: 39,
        },
    ] {
        assert!(matches!(
            current_result_action(retained, backwards, ResultPhase::Completed),
            CurrentResultAction::Refuse
        ));
    }
}

#[test]
fn current_receipt_requires_both_exact_signed_coordinates() {
    let current = ResultPosition {
        revision: 7,
        sequence: 41,
    };
    assert!(current_result_publication_matches(current, 7, 41));
    assert!(!current_result_publication_matches(current, 6, 41));
    assert!(!current_result_publication_matches(current, 7, 40));
    let out_of_signed_range = ResultPosition {
        revision: u64::MAX,
        sequence: u64::MAX,
    };
    assert!(!current_result_publication_matches(
        out_of_signed_range,
        -1,
        -1
    ));
}
