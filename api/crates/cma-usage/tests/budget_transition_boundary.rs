use cma_usage::budget_transition_rules::*;

#[test]
fn settings_revision_uses_exact_signed_bson_limit() {
    let max = i64::MAX as u64;
    assert_eq!(budget_transition_signed_revision(0), Some(0));
    assert_eq!(budget_transition_signed_revision(max), Some(i64::MAX));
    assert_eq!(budget_transition_signed_revision(max + 1), None);
}

#[test]
fn ledger_revision_advances_once_within_signed_bson_limit() {
    let max = i64::MAX as u64;
    assert!(matches!(
        budget_transition_next_revision(max - 1, Some(true)),
        BudgetTransitionRevision::Advance(value) if value == max
    ));
    assert!(matches!(
        budget_transition_next_revision(max, None),
        BudgetTransitionRevision::Unavailable
    ));
    assert!(matches!(
        budget_transition_next_revision(7, None),
        BudgetTransitionRevision::Advance(8)
    ));
    for revision in [0, max] {
        assert!(matches!(
            budget_transition_next_revision(revision, Some(false)),
            BudgetTransitionRevision::Stale
        ));
    }
}

#[test]
fn period_write_distinguishes_insert_and_exact_replace() {
    assert!(matches!(
        budget_transition_period_write(None),
        BudgetTransitionPeriodWrite::Insert
    ));
    assert!(matches!(
        budget_transition_period_write(Some(7)),
        BudgetTransitionPeriodWrite::Replace(7)
    ));
    assert!(matches!(
        budget_transition_period_write(Some(i64::MAX as u64)),
        BudgetTransitionPeriodWrite::Replace(i64::MAX)
    ));
    assert!(matches!(
        budget_transition_period_write(Some(i64::MAX as u64 + 1)),
        BudgetTransitionPeriodWrite::Unavailable
    ));
}

#[test]
fn settings_match_controls_the_counter_fence() {
    let snapshot = ["shard-0", "shard-1"];
    for matched in [0, 2] {
        assert!(matches!(
            budget_transition_counter_fence(matched, Some(&snapshot)),
            BudgetTransitionCounterFence::Stale
        ));
    }
    assert!(matches!(
        budget_transition_counter_fence::<&[&str]>(1, None),
        BudgetTransitionCounterFence::Ready
    ));
    assert!(matches!(
        budget_transition_counter_fence(1, Some(&snapshot)),
        BudgetTransitionCounterFence::Fence(value) if std::ptr::eq(value, &snapshot)
    ));
}

#[test]
fn only_a_successful_fenced_write_commits() {
    assert!(matches!(
        budget_transition_effect::<u8>(Ok(true)),
        BudgetTransitionEffect::Commit
    ));
    assert!(matches!(
        budget_transition_effect::<u8>(Ok(false)),
        BudgetTransitionEffect::AbortStale
    ));
    assert!(matches!(
        budget_transition_effect(Err("retain this error")),
        BudgetTransitionEffect::AbortError("retain this error")
    ));
}

#[test]
fn retryable_write_failures_return_stale_after_abort() {
    assert_eq!(budget_transition_aborted_error(false, false), None);
    for (transient, duplicate) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            budget_transition_aborted_error(transient, duplicate),
            Some(false)
        );
    }
}

#[test]
fn unknown_commit_is_not_a_stale_write() {
    assert_eq!(
        budget_transition_commit_result(BudgetTransitionCommit::Committed),
        Some(true)
    );
    assert_eq!(
        budget_transition_commit_result(BudgetTransitionCommit::Retry),
        Some(false)
    );
    assert_eq!(
        budget_transition_commit_result(BudgetTransitionCommit::Unknown),
        None
    );
    assert_eq!(
        budget_transition_commit_result(BudgetTransitionCommit::Failed),
        None
    );
}
