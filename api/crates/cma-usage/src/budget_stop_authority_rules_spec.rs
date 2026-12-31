verus! {

pub open spec fn budget_stop_retained(closures: Seq<Closure>) -> bool {
    exists |i: int| 0 <= i < closures.len() && (#[trigger] closures[i].reason is SpendStop)
}

pub open spec fn budget_stop_settings_fence_rule(
    ledger: Option<(&[Closure], u64)>, revision: u64, plan: BudgetStopSettingsFence,
) -> bool {
    let retained = ledger matches Some((closures, _)) && budget_stop_retained(closures@);
    match plan {
        BudgetStopSettingsFence::NoStop => !retained,
        BudgetStopSettingsFence::Unavailable => retained && revision > i64::MAX,
        BudgetStopSettingsFence::Write { settings, period } =>
            retained && settings as int == revision as int
                && (ledger matches Some((_, original_period)) && period == original_period),
    }
}

pub open spec fn budget_stop_receipt_commit_rule(
    commit: BudgetTransitionCommit, result: BudgetStopReceiptCommit,
) -> bool {
    &&& (result is Recorded) == (commit is Committed)
    &&& (result is Retry) == (commit is Retry)
    &&& (result is Unavailable) == (commit is Unknown || commit is Failed)
}

pub open spec fn budget_stop_enabled_policy_rule<P>(
    snapshot: Option<(Option<P>, u64)>, policy: Option<(P, u64)>,
) -> bool {
    match snapshot {
        Some((Some(enabled), revision)) => policy == Some((enabled, revision)),
        _ => policy.is_none(),
    }
}

pub open spec fn budget_stop_period_fence_rule(
    settings_matched: u64, revision: u64, plan: BudgetStopPeriodFence,
) -> bool {
    match plan {
        BudgetStopPeriodFence::NoStop => settings_matched != 1,
        BudgetStopPeriodFence::Unavailable => settings_matched == 1 && revision > i64::MAX,
        BudgetStopPeriodFence::Write(signed) => settings_matched == 1 && signed as int == revision as int,
    }
}

pub open spec fn budget_stop_receipt_reason_rule(fenced: bool, reason: Option<BudgetError>) -> bool {
    if fenced { reason == Some(BudgetError::PlatformExhausted) } else { reason.is_none() }
}

}
