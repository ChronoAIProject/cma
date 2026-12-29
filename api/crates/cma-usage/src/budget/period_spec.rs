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
    &&& prior.period_start == current.period_start
    &&& prior.period_end == current.period_end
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

}
