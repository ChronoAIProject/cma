use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn live_control_lease_rule(
    original: &ActiveOpLease,
    watch: AgentControlWatch<'_>,
    result: Option<ActiveOpLease>,
) -> bool {
    let prior = lease_facts(original);
    match watch {
        AgentControlWatch::Untracked =>
            result matches Some(lease) && lease_facts(&lease) == prior,
        AgentControlWatch::Tracked(None) => result.is_none(),
        AgentControlWatch::Tracked(Some(current)) => {
            let observed = lease_facts(current);
            let retains_identity = (observed.0, observed.1, observed.2, observed.3,
                observed.4, observed.6, observed.7)
                == (prior.0, prior.1, prior.2, prior.3, prior.4, prior.6, prior.7);
            let valid = retains_identity && observed.5 >= prior.5;
            match result {
                Some(lease) => valid && lease_facts(&lease) == observed,
                None => !valid,
            }
        },
    }
}

}
