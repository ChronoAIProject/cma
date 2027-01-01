verus! {

pub open spec fn released_snapshot_rule<T>(
    published: Option<T>,
    bootstrap_agent: Option<&str>,
    bootstrap_machine: Option<&str>,
    result: ReleasedRuntimeChoice<T>,
) -> bool {
    match result {
        ReleasedRuntimeChoice::Published(snapshot) => published == Some(snapshot),
        ReleasedRuntimeChoice::Bootstrap { agent, machine } => {
            &&& published is None
            &&& machine == bootstrap_machine
            &&& agent@ == match bootstrap_agent {
                Some(pin) => pin@,
                None => ""@,
            }
        }
    }
}

pub open spec fn managed_agent_release_rule(
    published_agent: Option<String>, bootstrap_agent: Option<&str>, result: Option<String>,
) -> bool {
    &&& (result is None) <==> (published_agent is None && bootstrap_agent is None)
    &&& (published_agent matches Some(pin) ==> result == Some(pin))
    &&& (bootstrap_agent matches Some(pin) ==> (published_agent is None ==>
        (result matches Some(selected) && selected@ == pin@)))
}

}
