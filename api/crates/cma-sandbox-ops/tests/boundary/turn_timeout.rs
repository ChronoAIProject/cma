use cma_sandbox_ops::reconciliation_direct_attempt_rules::DirectStoreFailure;
use cma_sandbox_ops::worker::turn_timeout_rules::{
    turn_timeout_attempt_outcome, turn_timeout_candidate, turn_timeout_overdue_ms,
    turn_timeout_page_complete,
};

#[test]
fn turn_timeout_candidate_rule() {
    let policy = String::from("original command");
    assert!(turn_timeout_candidate(None::<(&String, bool, i64)>, 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, false, 21)), 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, true, 20)), 21).is_none());
    let selected = turn_timeout_candidate(Some((&policy, true, 21)), 21).unwrap();
    assert!(std::ptr::eq(selected, &policy));
}

#[test]
fn turn_timeout_page_complete_rule() {
    assert!(turn_timeout_page_complete(0, 32));
    assert!(turn_timeout_page_complete(31, 32));
    assert!(!turn_timeout_page_complete(32, 32));
    assert!(!turn_timeout_page_complete(33, 32));
}

#[test]
fn turn_timeout_overdue_ms_rule() {
    assert_eq!(turn_timeout_overdue_ms(15, 15), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MIN, i64::MAX), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MAX, i64::MIN), i64::MAX);
    assert_eq!(turn_timeout_overdue_ms(15, -3), 18);
}

#[test]
fn turn_timeout_attempt_outcome_rule() {
    use DirectStoreFailure::{Conflict, Missing, Other, Unavailable};

    assert_eq!(turn_timeout_attempt_outcome(None), Some("attempt_deadline"));
    assert_eq!(turn_timeout_attempt_outcome(Some(Ok(()))), None);
    assert_eq!(
        turn_timeout_attempt_outcome(Some(Err(Conflict))),
        Some("changed")
    );
    for error in [Missing, Other, Unavailable] {
        assert_eq!(
            turn_timeout_attempt_outcome(Some(Err(error))),
            Some("terminal_unconfirmed")
        );
    }
}

#[tokio::test]
async fn sweep_retains_full_page_and_clears_short_page() {
    use cma_sandbox_ops::worker::turn_timeout_sweep::{
        settle_candidate, Candidate, TurnTimeoutSweep,
    };
    use layer2_core::{sandbox::store::InMemorySandboxStore, AgentId};

    let store = InMemorySandboxStore::default();
    let mut sweep = TurnTimeoutSweep::default();
    let row = |id: &str, deadline_at_ms| Candidate {
        id: AgentId(id.into()),
        deadline_at_ms,
    };
    let full_page = vec![row("first", 7), row("second", 9)];
    assert!(!sweep.run(&store, None, full_page, 2, 10).await);
    let after = sweep.after().unwrap();
    assert_eq!(after.id.as_str(), "second");
    assert_eq!(after.deadline_at_ms, 9);
    assert!(settle_candidate(&store, after).await.is_ok());

    assert!(sweep.run(&store, None, vec![row("third", 11)], 2, 12).await);
    assert!(sweep.after().is_none());
}
