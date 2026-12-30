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

pub open spec fn adopted_period_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    result: Result<(), BudgetError>,
) -> bool {
    &&& same_period_context(prior, current)
    &&& prior.spent == current.spent && prior.reserved == current.reserved
    &&& match result {
        Ok(()) => adoptable_end(prior, policy, current.period_end),
        Err(error) => {
            &&& current.period_end == prior.period_end
            &&& !(exists|end: u64| #[trigger] adoptable_end(prior, policy, end))
            &&& if exists|bounds: (u64, u64)| #[trigger] super::platform::platform_period_bounds_rule(policy, Ok(bounds)) {
                error == BudgetError::Unavailable
            } else {
                error == BudgetError::InvalidPolicy
            }
        },
    }
}

pub open spec fn admissible_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    now: u64, result: Result<u64, BudgetError>,
) -> bool {
    if exists|end: u64| #[trigger] adoptable_end(prior, policy, end) {
        &&& adopted_period_rule(prior, current, policy, Ok(()))
        &&& if now < current.period_end { committed_rule(current, policy, now, result) }
            else { result == Err(BudgetError::Unavailable) }
    } else {
        match result {
            Ok(_) => false,
            Err(error) => adopted_period_rule(prior, current, policy, Err(error)),
        }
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

}
