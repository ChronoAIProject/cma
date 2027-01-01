verus! {

pub open spec fn first_binding_absent_rule(stored: bool, named: bool, unbound: bool) -> bool {
    unbound <==> !(stored || named)
}

pub open spec fn first_binding_launch_rule(
    bound: Option<BoundCommand>,
    named: bool,
    outcome: Result<(), LaunchRefusal>,
) -> bool {
    match outcome {
        Ok(()) => match bound {
            Some(command) => command.of_owner && command.has_response,
            None => !named,
        },
        Err(LaunchRefusal::Owner) => bound matches Some(command) && !command.of_owner,
        Err(LaunchRefusal::Response) => bound matches Some(command) && command.of_owner && !command.has_response,
        Err(LaunchRefusal::Missing) => bound is None && named,
    }
}

pub open spec fn first_binding_policy_rule(stored: Option<u64>, revision: u64) -> bool {
    &&& stored is None ==> revision == 0
    &&& stored matches Some(kept) ==> revision == kept
}

} // verus!
