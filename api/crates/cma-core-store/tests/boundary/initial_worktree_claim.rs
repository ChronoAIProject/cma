use cma_core_store::initial_worktree_claim::rules::{
    initial_claim_history_matches, initial_claim_lease_matches, initial_claim_qualifies,
    initial_claim_unused, initial_claim_work_is_empty, InitialLease, InitialWork,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn initial_claim_requires_pristine_authority() {
    let start = || InitialLease {
        kind: MajorOpKind::StartAgent,
        phase: OpExecPhase::Executing,
        fence: 1,
        origin: 1,
    };
    assert!(initial_claim_lease_matches(
        AgentStatus::Starting,
        Some(start()),
        1
    ));
    assert!(!initial_claim_lease_matches(
        AgentStatus::Ready,
        Some(start()),
        1
    ));
    assert!(!initial_claim_lease_matches(AgentStatus::Starting, None, 1));
    let later = InitialLease {
        origin: 2,
        ..start()
    };
    assert!(!initial_claim_lease_matches(
        AgentStatus::Starting,
        Some(later),
        1
    ));
    let empty = InitialWork {
        attempts: 0,
        cleanup_not_before: false,
        cleanup_debt: 0,
        receipts: 0,
        original_open: false,
        resolved_skills: false,
        warm_conversation: false,
        live_skills: 0,
        pre_restart_command: false,
        worktree_recoveries: 0,
        requested_stop: false,
        failed: false,
        ready: false,
        conversation: false,
        runtime_generation: false,
        conversation_operation: false,
        active_turn: false,
        turn_timeout: false,
        queued_messages: 0,
    };
    assert!(initial_claim_work_is_empty(empty));
    assert!(!initial_claim_work_is_empty(InitialWork {
        queued_messages: 1,
        ..empty
    }));
    assert!(!initial_claim_work_is_empty(InitialWork {
        active_turn: true,
        ..empty
    }));
    assert!(initial_claim_history_matches(
        Some(1),
        true,
        Some(0),
        Some(0)
    ));
    assert!(!initial_claim_history_matches(None, true, Some(0), Some(0)));
    assert!(!initial_claim_history_matches(
        Some(1),
        false,
        Some(0),
        Some(0)
    ));
    assert!(!initial_claim_history_matches(Some(1), true, Some(0), None));
}

#[test]
fn initial_claim_needs_its_lease_its_empty_work_and_the_stored_row() {
    let start = |origin| InitialLease {
        kind: MajorOpKind::StartAgent,
        phase: OpExecPhase::Executing,
        fence: 1,
        origin,
    };
    let empty = InitialWork {
        attempts: 0,
        cleanup_not_before: false,
        cleanup_debt: 0,
        receipts: 0,
        original_open: false,
        resolved_skills: false,
        warm_conversation: false,
        live_skills: 0,
        pre_restart_command: false,
        worktree_recoveries: 0,
        requested_stop: false,
        failed: false,
        ready: false,
        conversation: false,
        runtime_generation: false,
        conversation_operation: false,
        active_turn: false,
        turn_timeout: false,
        queued_messages: 0,
    };
    let used = InitialWork {
        receipts: 1,
        ..empty
    };
    let starting = AgentStatus::Starting;
    assert!(initial_claim_unused(starting, Some(start(1)), 1, empty));
    assert!(!initial_claim_unused(starting, Some(start(2)), 1, empty));
    assert!(!initial_claim_unused(starting, Some(start(1)), 1, used));
    assert!(!initial_claim_unused(starting, None, 1, empty));
}

#[test]
fn a_revision_asks_its_two_claims_only_behind_a_previous_row() {
    use std::cell::Cell;

    // (previous row, current claim unused, previous row confirms it) -> (answer, questions asked)
    for (previous, unused, retained, expected, asked) in [
        (Some(7), true, true, true, (1, 1)),
        (Some(7), true, false, false, (1, 1)),
        (Some(7), false, true, false, (1, 0)),
        (None, true, true, false, (0, 0)),
    ] {
        let (current, stored) = (Cell::new(0), Cell::new(0));
        let qualifies = initial_claim_qualifies(
            previous,
            || {
                current.set(current.get() + 1);
                unused
            },
            |row| {
                assert_eq!(row, 7);
                stored.set(stored.get() + 1);
                retained
            },
        );
        assert_eq!(qualifies, expected);
        assert_eq!((current.get(), stored.get()), asked);
    }
}
