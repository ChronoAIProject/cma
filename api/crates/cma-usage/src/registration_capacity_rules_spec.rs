verus! {

#[cfg(feature = "reporting")]
pub open spec fn registration_commit_rule<E>(result: CommitResolution<E>, disposition: RegistrationCommit<E>) -> bool {
    match result {
        CommitResolution::Committed => disposition is Return,
        CommitResolution::Retry(_) => disposition is Retry,
        CommitResolution::Unknown(error) => disposition == RegistrationCommit::Unknown(error),
        CommitResolution::Failed(error) => disposition == RegistrationCommit::Failed(error),
    }
}

pub open spec fn registration_evidence_next_rule(found: bool, index: usize, next: RegistrationEvidence) -> bool {
    match next {
        RegistrationEvidence::Known => found,
        RegistrationEvidence::Find { index: selected } => !found && index < REGISTRATION_EVIDENCE_COUNT && selected == index,
        RegistrationEvidence::Unknown => !found && index >= REGISTRATION_EVIDENCE_COUNT,
    }
}

pub open spec fn registration_open_rule(writes_enabled: bool, marker: RegistrationMarker, open: RegistrationOpen) -> bool {
    match open {
        RegistrationOpen::MissingActivation => writes_enabled && marker is Missing,
        RegistrationOpen::Open { activated, quarantine } => {
            &&& !(writes_enabled && marker is Missing)
            &&& activated == (!(marker is Missing))
            &&& quarantine == (marker is Unreadable)
        },
    }
}

pub open spec fn registration_retained_count_rule(
    activation: Option<i64>, count: Option<i64>, result: Result<u64, RegistrationCountError>,
) -> bool {
    if activation is Some && activation->0 >= 0 {
        if count is Some && count->0 >= 0 {
            result matches Ok(value) && value as int == count->0 as int
        } else {
            result == Err(RegistrationCountError::Count)
        }
    } else {
        result == Err(RegistrationCountError::Activation)
    }
}

pub open spec fn registration_upper_bound_rule(limit: Option<u32>, bound: i64) -> bool {
    bound == match limit {
        Some(limit) => limit as i64,
        None => i64::MAX,
    }
}

pub open spec fn registration_unactivated_rule(limit: Option<u32>, required: bool, observed: bool, allowed: bool) -> bool {
    allowed == (limit is None && !required && !observed)
}

pub open spec fn registration_availability_read_rule(
    limit: Result<Option<u32>, ()>, required: bool, plan: RegistrationAvailability,
) -> bool {
    match plan {
        RegistrationAvailability::Refuse => limit is Err,
        RegistrationAvailability::CheckObservation { upper } => limit == Ok(None) && !required && upper == i64::MAX as u64,
        RegistrationAvailability::ReadCount { upper } => match limit {
            Ok(Some(limit)) => upper == limit as u64,
            Ok(None) => required && upper == i64::MAX as u64,
            Err(()) => false,
        },
    }
}

pub open spec fn registration_available_count_rule(count: Result<u64, RegistrationCountError>, upper: u64, allowed: bool) -> bool {
    allowed == (count matches Ok(value) && value < upper)
}

pub open spec fn registration_body_failure_rule<E>(
    failure: RegistrationBodyFailure<E>, disposition: RegistrationBodyDisposition<E>,
) -> bool {
    match failure {
        RegistrationBodyFailure::Unreadable => disposition is Refuse,
        RegistrationBodyFailure::Driver { error, retry } => {
            if retry { disposition is Retry } else { disposition == RegistrationBodyDisposition::Driver(error) }
        },
    }
}

pub open spec fn registration_activation_retry_rule(driver: Option<bool>, retry: bool) -> bool {
    retry == (driver == Some(true))
}

}
