verus! {

pub open spec fn projected_cloud(
    policy: &PlatformBudgetPolicy, ledger: &PlatformPeriodLedger, now: u64,
) -> Option<int> {
    match (policy.cloud, ledger.cloud) {
        (Some(cloud), Some(observation)) => {
            let age = now as int - observation.observed_through;
            let projection = observation.units as int
                + (age * cloud.run_rate_units_per_day + 86_399) / 86_400;
            if age < 0 || age > cloud.max_observation_age_seconds || projection > i64::MAX {
                None
            } else {
                Some(projection)
            }
        },
        _ => None,
    }
}

pub open spec fn cloud_committed_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<u64, BudgetError>,
) -> bool {
    match (projected_cloud(policy, ledger, now), result) {
        (Some(expected), Ok(actual)) => actual == expected,
        (None, Err(BudgetError::Unavailable)) => true,
        _ => false,
    }
}

pub open spec fn committed_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<u64, BudgetError>,
) -> bool {
    match projected_cloud(policy, ledger, now) {
        Some(cloud) => {
            let total = ledger.spent as int + ledger.reserved + ledger.adjustments + cloud;
            match result {
                Ok(actual) => actual == total && total <= i64::MAX,
                Err(BudgetError::Unavailable) => total > i64::MAX,
                _ => false,
            }
        },
        None => result == Err(BudgetError::Unavailable),
    }
}

pub open spec fn same_period_evidence(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
) -> bool {
    &&& same_period_context(prior, current)
    &&& prior.period_end == current.period_end
}

pub open spec fn same_period_context(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
) -> bool {
    &&& prior.period_start == current.period_start
    &&& prior.settings_revision == current.settings_revision
    &&& prior.adjustments == current.adjustments
    &&& prior.cloud == current.cloud
    &&& prior.closures@ == current.closures@
    &&& prior.evaluated_at == current.evaluated_at
    &&& prior.revision == current.revision
}

pub open spec fn settled_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    reserved: u64, debit: u64, result: Result<(), BudgetError>,
) -> bool {
    let spent = prior.spent as int + debit;
    &&& same_period_evidence(prior, current)
    &&& if reserved <= prior.reserved && spent <= i64::MAX {
        result == Ok(()) && current.spent == spent && current.reserved as int + reserved == prior.reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.spent == prior.spent
            && current.reserved == prior.reserved
    }
}

pub open spec fn released_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    reserved: u64, result: Result<(), BudgetError>,
) -> bool {
    &&& same_period_evidence(prior, current)
    &&& current.spent == prior.spent
    &&& if reserved <= prior.reserved {
        result == Ok(()) && current.reserved as int + reserved == prior.reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.reserved == prior.reserved
    }
}

pub open spec fn retained_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    extra: u64, result: Result<(), BudgetError>,
) -> bool {
    let reserved = prior.reserved as int + extra;
    &&& same_period_evidence(prior, current)
    &&& current.spent == prior.spent
    &&& if reserved <= i64::MAX {
        result == Ok(()) && current.reserved == reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.reserved == prior.reserved
    }
}


pub open spec fn liability_rule(ledger: &PlatformPeriodLedger, result: bool) -> bool {
    result <==> ledger.spent > 0 || ledger.reserved > 0 || ledger.adjustments > 0
}

pub open spec fn adoptable_end(
    prior: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, end: u64,
) -> bool {
    &&& super::platform::ordered_timestamps(policy, prior.period_start, end)
    &&& (end == prior.period_end || liability_rule(prior, false))
}

pub open spec fn planned_period_end_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, result: Result<u64, BudgetError>,
) -> bool {
    match result {
        Ok(end) => adoptable_end(ledger, policy, end),
        Err(error) => {
            &&& !(exists|end: u64| #[trigger] adoptable_end(ledger, policy, end))
            &&& if exists|bounds: (u64, u64)| #[trigger] super::platform::platform_period_bounds_rule(policy, Ok(bounds)) {
                error == BudgetError::Unavailable
            } else {
                error == BudgetError::InvalidPolicy
            }
        },
    }
}

pub open spec fn adopted_period_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    result: Result<(), BudgetError>,
) -> bool {
    &&& same_period_context(prior, current)
    &&& prior.spent == current.spent && prior.reserved == current.reserved
    &&& match result {
        Ok(()) => planned_period_end_rule(prior, policy, Ok(current.period_end)),
        Err(error) => current.period_end == prior.period_end
            && planned_period_end_rule(prior, policy, Err(error)),
    }
}

pub open spec fn admissible_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<(u64, u64), BudgetError>,
) -> bool {
    match result {
        Ok((end, amount)) => usable_spend(ledger, policy, now, end, amount),
        Err(error) => {
            &&& !(exists|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount))
            &&& if exists|end: u64| #[trigger] adoptable_end(ledger, policy, end) {
                error == BudgetError::Unavailable
            } else {
                planned_period_end_rule(ledger, policy, Err(error))
            }
        },
    }
}

pub open spec fn commitment_decision_rule(
    committed: u64, liability: u64, levels: SpendLevels, existing_warning: bool,
    result: CommitmentDecision,
) -> bool {
    let total = committed as int + liability;
    let fits = committed < levels.disposable && total <= levels.disposable;
    match result {
        CommitmentDecision::Unavailable => total > i64::MAX,
        CommitmentDecision::Exhausted { stop, warn } =>
            total <= i64::MAX && !fits && (stop <==> committed >= levels.disposable)
            && (warn <==> committed >= levels.warning && !existing_warning),
        CommitmentDecision::Allowed { total: updated, warn } =>
            total <= i64::MAX && fits && updated == total
            && (warn <==> total >= levels.warning && !existing_warning),
    }
}

pub open spec fn record_cloud_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, observation: CloudObservation,
    result: Result<(), BudgetError>,
) -> bool {
    let valid = prior.period_start <= observation.observed_through <= prior.period_end
        && observation.units <= i64::MAX;
    &&& current.period_start == prior.period_start && current.period_end == prior.period_end
    &&& current.settings_revision == prior.settings_revision
    &&& current.spent == prior.spent && current.reserved == prior.reserved
    &&& current.adjustments == prior.adjustments && current.closures@ == prior.closures@
    &&& current.evaluated_at == prior.evaluated_at && current.revision == prior.revision
    &&& if valid {
        let older = match prior.cloud {
            Some(old) => old.observed_through > observation.observed_through,
            None => false,
        };
        result == Ok(()) && current.cloud == if older { prior.cloud } else { Some(observation) }
    } else {
        result == Err(BudgetError::InvalidPolicy) && current.cloud == prior.cloud
    }
}

pub open spec fn closure_present(ledger: &PlatformPeriodLedger, reason: ClosureReason, result: bool) -> bool {
    result <==> super::spend::has_closure(ledger.closures@, reason, ledger.closures@.len() as int)
}

pub open spec fn usable_spend(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64, end: u64, amount: u64,
) -> bool {
    adoptable_end(ledger, policy, end) && now < end && committed_rule(ledger, policy, now, Ok(amount))
}

pub open spec fn same_reason_rule(first: ClosureReason, second: ClosureReason, result: bool) -> bool {
    result <==> first == second
}

pub open spec fn closure_evidence_rule(
    reason: ClosureReason, now: u64, revision: u64, committed: u64, result: Closure,
) -> bool {
    result == closure_evidence(reason, now, revision, committed)
}

pub open spec fn refusal_evidence_rule(
    reason: BudgetError, committed: u64, revision: u64, now: u64,
    unavailable: bool, stop: bool, warn: bool, result: Refusal,
) -> bool {
    result.reason == reason && result.closures@ =~= planned_refusals(committed, revision, now, unavailable, stop, warn)
}

pub open spec fn unavailable_plan_rule(committed: u64, enter: bool, result: AdmissionPlan) -> bool {
    result == unavailable_decision(committed, enter)
}

pub open spec fn closure_evidence(reason: ClosureReason, now: u64, revision: u64, committed: u64) -> Closure {
    Closure { reason, since: now, settings_revision: revision, committed_at_entry: committed }
}

pub open spec fn planned_refusals(
    committed: u64, revision: u64, now: u64, unavailable: bool, stop: bool, warn: bool,
) -> Seq<Closure> {
    (if unavailable { seq![closure_evidence(ClosureReason::MeteringUnavailable, now, revision, committed)] } else { seq![] })
        + (if stop { seq![closure_evidence(ClosureReason::SpendStop, now, revision, committed)] } else { seq![] })
        + (if warn { seq![closure_evidence(ClosureReason::SpendWarning, now, revision, committed)] } else { seq![] })
}

pub open spec fn unavailable_decision(committed: u64, enter: bool) -> AdmissionPlan {
    AdmissionPlan::Refuse { reason: BudgetError::Unavailable, committed, unavailable: enter, stop: false, warn: false }
}

pub open spec fn commitment_plan_matches(
    usable: u64, end: u64, liability: u64, levels: SpendLevels, existing_warning: bool, result: AdmissionPlan,
) -> bool {
    let total = usable as int + liability;
    let fits = usable < levels.disposable && total <= levels.disposable;
    if total > i64::MAX {
        result == unavailable_decision(usable, true)
    } else if fits {
        result == AdmissionPlan::Approve {
            period_end: end, total: total as u64, warn: total >= levels.warning && !existing_warning,
        }
    } else {
        result == AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted, committed: usable, unavailable: false,
            stop: usable >= levels.disposable, warn: usable >= levels.warning && !existing_warning,
        }
    }
}

pub open spec fn plan_admission_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, liability: u64, now: u64,
    result: AdmissionPlan,
) -> bool {
    if closure_present(ledger, ClosureReason::SpendStop, true) {
        result == AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted, committed: 0, unavailable: false, stop: false, warn: false,
        }
    } else if closure_present(ledger, ClosureReason::MeteringUnavailable, true) {
        result == unavailable_decision(0, false)
    } else {
        let spend_exists = exists|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount);
        let levels_exist = exists|levels: SpendLevels| #[trigger] super::platform::platform_levels_rule(policy, Ok(levels));
        &&& (!spend_exists ==> result == unavailable_decision(0, true))
        &&& (forall|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount) ==> {
            &&& (!levels_exist ==> result == unavailable_decision(amount, true))
            &&& (forall|levels: SpendLevels| #[trigger] super::platform::platform_levels_rule(policy, Ok(levels)) ==>
                commitment_plan_matches(amount, end, liability, levels,
                    closure_present(ledger, ClosureReason::SpendWarning, true), result))
        })
    }
}

pub open spec fn admission_update_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, period_end: u64,
    liability: u64, revision: u64, now: u64, total: u64, warn: bool, entered: Seq<Closure>,
) -> bool {
    let reserved = prior.reserved as int + liability;
    &&& current.period_start == prior.period_start && current.period_end == period_end
    &&& current.settings_revision >= prior.settings_revision && current.settings_revision >= revision
    &&& (current.settings_revision == prior.settings_revision || current.settings_revision == revision)
    &&& current.reserved == if reserved > u64::MAX { u64::MAX as int } else { reserved }
    &&& current.spent == prior.spent && current.adjustments == prior.adjustments
    &&& current.cloud == prior.cloud && current.evaluated_at == prior.evaluated_at && current.revision == prior.revision
    &&& entered =~= if warn { seq![closure_evidence(ClosureReason::SpendWarning, now, revision, total)] } else { seq![] }
    &&& current.closures@ =~= prior.closures@ + entered
}

pub open spec fn admission_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    revision: u64, liability: u64, now: u64, result: Result<Vec<Closure>, Refusal>,
) -> bool {
    exists|plan: AdmissionPlan| #[trigger] plan_admission_rule(prior, policy, liability, now, plan)
        && match (plan, result) {
            (AdmissionPlan::Approve { period_end, total, warn }, Ok(entered)) =>
                admission_update_rule(prior, current, period_end, liability, revision, now, total, warn, entered@),
            (AdmissionPlan::Refuse { reason, committed, unavailable, stop, warn }, Err(refusal)) =>
                *prior == *current && refusal.reason == reason
                    && refusal.closures@ =~= planned_refusals(committed, revision, now, unavailable, stop, warn),
            _ => false,
        }
}


}
