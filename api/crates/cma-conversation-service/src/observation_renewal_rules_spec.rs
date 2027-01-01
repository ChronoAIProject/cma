verus! {

pub open spec fn observation_renewal_rule(
    retained: Option<Ordering>, proposed: Option<Ordering>, result: &ObservationRenewal,
) -> bool {
    let current = retained matches Some(Ordering::Less);
    let next_live = proposed matches Some(Ordering::Less);
    match result {
        ObservationRenewal::Revoke => !current || (proposed is Some && !next_live),
        ObservationRenewal::ObserveProposed => current && proposed is None,
        ObservationRenewal::Renew => current && next_live,
    }
}
}
