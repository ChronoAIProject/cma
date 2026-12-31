verus! {

pub open spec fn recovery_agent_rule<T, E>(
    observed: &Result<Option<T>, E>,
    result: &Result<T, MissingRecovery>,
) -> bool {
    match result {
        Ok(agent) => observed matches Ok(Some(original)) && agent == original,
        Err(MissingRecovery::Superseded) => observed matches Ok(None),
        Err(MissingRecovery::StoreUnavailable) => observed is Err,
        Err(_) => false,
    }
}

pub open spec fn recovery_after_inspection_rule<E>(
    inspection: &Result<bool, E>,
    eligible: bool,
    result: Result<(), MissingRecovery>,
) -> bool {
    match result {
        Ok(()) => inspection matches Ok(false) && eligible,
        Err(MissingRecovery::NotEligible) => inspection matches Ok(false) && !eligible,
        Err(MissingRecovery::InspectionParked) => inspection matches Ok(true),
        Err(MissingRecovery::StoreUnavailable) => inspection is Err,
        Err(_) => false,
    }
}

pub open spec fn recovery_after_capacity_rule(
    revision: u64,
    observed: Option<CapacityObservation>,
    outcome: Result<(), MissingRecovery>,
) -> bool {
    match outcome {
        Ok(()) => observed is None
            || (observed matches Some(CapacityObservation::Ordinary { expected_revision })
                && expected_revision == revision),
        Err(MissingRecovery::Superseded) =>
            observed matches Some(CapacityObservation::Ordinary { expected_revision })
                && expected_revision != revision,
        Err(MissingRecovery::AlreadyScheduled) =>
            observed matches Some(CapacityObservation::Recovered),
        Err(MissingRecovery::CapacityDeferred) =>
            observed matches Some(CapacityObservation::Deferred),
        Err(MissingRecovery::CapacityInvalidEvidence) =>
            observed matches Some(CapacityObservation::InvalidEvidence),
        Err(MissingRecovery::CapacityUnavailable) =>
            observed matches Some(CapacityObservation::Unavailable),
        Err(_) => false,
    }
}

pub open spec fn reconciliation_pending_rule(observed: MissingRecovery, pending: bool) -> bool {
    pending <==> observed is ReconciliationPending
}

}
