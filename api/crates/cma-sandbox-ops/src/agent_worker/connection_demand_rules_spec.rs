verus! {

pub open spec fn connection_demand_rule(
    attached: bool, check_eligibility: bool, eligible: bool,
    active: bool, demand: Option<Option<bool>>, route: ConnectionDemand,
) -> bool {
    let ineligible = check_eligibility && !eligible;
    let refusal = !attached && (ineligible || (!active && demand == Some(Some(false))));
    let probe = !attached && !ineligible && !active && demand == Some(None);
    &&& (route is Skip <==> refusal)
    &&& (route is ReadDemand <==> probe)
    &&& (route is Retain <==> !refusal && !probe)
}

}
