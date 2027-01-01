use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn command_ledger_admission_refusal_rule(
    refusal: AdmissionRefusal,
    result: &CommandLedgerError,
) -> bool {
    match refusal {
        AdmissionRefusal::Budget(reason) => result == &CommandLedgerError::Budget(reason),
        AdmissionRefusal::Paused => result is AdmissionPaused,
        AdmissionRefusal::Capacity(CapacityKind::ActiveSessions) => result is SessionCapacityUnavailable,
        AdmissionRefusal::Capacity(_) => result is Unavailable,
    }
}

pub open spec fn agent_operation_admission_refusal_rule(
    refusal: AdmissionRefusal,
    result: &AgentOperationError,
) -> bool {
    match refusal {
        AdmissionRefusal::Budget(reason) => result == &AgentOperationError::Budget(reason),
        AdmissionRefusal::Paused => result is AdmissionPaused,
        AdmissionRefusal::Capacity(CapacityKind::ActiveSessions) => result is SessionCapacityUnavailable,
        AdmissionRefusal::Capacity(kind) => result matches AgentOperationError::Unavailable(detail)
            && detail@ == if kind is Registrations {
                "registration capacity is unavailable"@
            } else {
                "retained home capacity is unavailable"@
            },
    }
}

pub open spec fn effective_home_limit_rule(
    ceilings: &AdmissionCeilings, deployment: u16, result: Option<u32>,
) -> bool {
    if deployment == 0 {
        result == ceilings.retained_homes
    } else {
        match ceilings.retained_homes {
            None => result == Some(deployment as u32),
            Some(homes) => match result {
                Some(capacity) => capacity <= homes && capacity <= deployment
                    && (capacity == homes || capacity == deployment),
                None => false,
            },
        }
    }
}

pub open spec fn reserve_fits_rule(reserve: Option<u32>, ceiling: Option<u32>, result: bool) -> bool {
    result <==> (reserve is None || ceiling is None || reserve->Some_0 <= ceiling->Some_0)
}

pub open spec fn reserves_fit_rule(policy: &AdmissionCeilings, result: bool) -> bool {
    result <==> reserve_fits_rule(policy.existing_reserve.retained_homes, policy.retained_homes, true)
        && reserve_fits_rule(policy.existing_reserve.active_sessions, policy.active_sessions, true)
}

pub open spec fn admission_validation_rule(
    policy: &AdmissionCeilings, result: Result<(), StoreError>,
) -> bool {
    match result {
        Ok(()) => reserves_fit_rule(policy, true),
        Err(StoreError::Malformed(message)) =>
            reserves_fit_rule(policy, false) && message@ == "existing reserve exceeds its ceiling"@,
        _ => false,
    }
}

}
