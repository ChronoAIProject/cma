verus! {

pub open spec fn prepared_placement_rule(
    observed: Option<(&str, &str)>, agent: &str, sandbox: &str, allowed: bool,
) -> bool {
    allowed <==> match observed {
        Some((actual_agent, actual_sandbox)) => (actual_agent@, actual_sandbox@) == (agent@, sandbox@),
        None => false,
    }
}

}
