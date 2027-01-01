verus! {

pub open spec fn restart_connection_rule<V>(unchanged: bool, stored: Option<V>, status: AgentStatus, result: Connection<V>) -> bool {
    let open = status is Ready || status is Working || status is WaitingApproval || status is Paused;
    match result {
        Connection::Absent => unchanged && stored is None,
        Connection::Stored(value) => unchanged && open && stored == Some(value),
        Connection::Refused => !unchanged || (stored is Some && !open),
    }
}

pub open spec fn restart_runtime_rule<H>(generation: Option<u64>, boot: Option<&str>, home: Option<H>, result: Option<(u64, &str, H)>) -> bool {
    match result {
        Some((known, started, attached)) => generation == Some(known) && boot == Some(started) && home == Some(attached),
        None => generation is None || boot is None || home is None,
    }
}

pub open spec fn restart_conversation_rule(open: Option<&str>, agent: Option<&str>, result: bool) -> bool {
    result == (open matches Some(open) && agent matches Some(agent) && open@ == agent@)
}

} // verus!
