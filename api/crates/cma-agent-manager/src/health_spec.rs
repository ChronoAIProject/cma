verus! {

pub open spec fn worker_availability_rule(required: bool, state: &str, available: bool) -> bool {
    available == (!required || state@ == "running"@)
}

pub open spec fn startup_grace_rule(age_ns: u128, allowed: bool) -> bool {
    allowed == (age_ns < 5_000_000_000)
}

pub open spec fn dependency_rule(
    age_ns: Option<u128>,
    failure: Option<&str>,
    result: Option<&str>,
) -> bool {
    match age_ns {
        None => result.is_some() && result.unwrap()@ == "pending"@,
        Some(age) => {
            if age >= 5_000_000_000 {
                result.is_some() && result.unwrap()@ == "stale"@
            } else {
                result == failure
            }
        }
    }
}

pub open spec fn readiness_rule(
    dependency_failure: bool,
    execution_available: bool,
    result: Option<&str>,
) -> bool {
    match result {
        None => !dependency_failure && execution_available,
        Some(reason) => (dependency_failure && reason@ == "store"@)
            || (!dependency_failure && !execution_available && reason@ == "workers"@),
    }
}

}
