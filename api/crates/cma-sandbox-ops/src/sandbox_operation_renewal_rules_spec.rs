use cma_sandbox_domain::lease::lease_facts;

verus! {
pub open spec fn matching_watch_lease_rule(
    original: &ActiveOpLease, confirmed: &ActiveOpLease, result: Option<ActiveOpLease>,
) -> bool {
    let prior = lease_facts(original);
    let observed = lease_facts(confirmed);
    let same_identity = (prior.0, prior.1, prior.2, prior.3, prior.4, prior.6, prior.7)
        == (observed.0, observed.1, observed.2, observed.3, observed.4, observed.6, observed.7);
    match result {
        Some(lease) => same_identity && lease_facts(&lease) == observed,
        None => !same_identity,
    }
}
}
