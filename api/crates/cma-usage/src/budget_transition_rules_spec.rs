verus! {

pub open spec fn budget_transition_signed_rule(revision: u64, result: Option<i64>) -> bool {
    if revision <= i64::MAX {
        result == Some(revision as i64)
    } else {
        result.is_none()
    }
}

pub open spec fn budget_transition_successor_rule(
    revision: u64, counter_match: Option<bool>, result: BudgetTransitionRevision,
) -> bool {
    match result {
        BudgetTransitionRevision::Stale => counter_match == Some(false),
        BudgetTransitionRevision::Advance(next) =>
            counter_match != Some(false) && next as int == revision as int + 1 && next <= i64::MAX,
        BudgetTransitionRevision::Unavailable =>
            counter_match != Some(false) && revision >= i64::MAX,
    }
}

pub open spec fn budget_transition_period_rule(
    expected: Option<u64>, plan: BudgetTransitionPeriodWrite,
) -> bool {
    match plan {
        BudgetTransitionPeriodWrite::Insert => expected.is_none(),
        BudgetTransitionPeriodWrite::Replace(revision) =>
            expected matches Some(old) && old <= i64::MAX && revision as int == old as int,
        BudgetTransitionPeriodWrite::Unavailable =>
            expected matches Some(old) && old > i64::MAX,
    }
}

pub open spec fn budget_transition_fence_rule<C>(
    matched: u64, counters: Option<C>, stage: BudgetTransitionCounterFence<C>,
) -> bool {
    match stage {
        BudgetTransitionCounterFence::Stale => matched != 1,
        BudgetTransitionCounterFence::Ready => matched == 1 && counters.is_none(),
        BudgetTransitionCounterFence::Fence(snapshot) => matched == 1 && counters == Some(snapshot),
    }
}

pub open spec fn budget_transition_effect_rule<E>(
    write: Result<bool, E>, effect: BudgetTransitionEffect<E>,
) -> bool {
    match effect {
        BudgetTransitionEffect::Commit => write == Ok(true),
        BudgetTransitionEffect::AbortStale => write == Ok(false),
        BudgetTransitionEffect::AbortError(error) => write == Err(error),
    }
}

pub open spec fn budget_transition_aborted_error_rule(
    transient: bool, duplicate: bool, result: Option<bool>,
) -> bool {
    if transient || duplicate { result == Some(false) } else { result.is_none() }
}

pub open spec fn budget_transition_commit_rule(
    commit: BudgetTransitionCommit, result: Option<bool>,
) -> bool {
    &&& (result == Some(true)) == (commit is Committed)
    &&& (result == Some(false)) == (commit is Retry)
    &&& result.is_none() == (commit is Unknown || commit is Failed)
}

}
