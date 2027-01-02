verus! {

pub open spec fn due_search_rule(startups: StartupReach, cooldowns: bool, unrestricted: bool) -> bool {
    unrestricted <==> startups is Every && !cooldowns
}

pub open spec fn due_search_empty_rule(startups: StartupReach, cooldowns: bool, known_empty: bool, ends: bool) -> bool {
    ends <==> known_empty && startups is Every && !cooldowns
}

pub open spec fn due_reader_rule<R>(owned: Option<R>, hints_active: bool, reader: DiscoveryReader<R>) -> bool {
    match owned {
        None => reader is Every,
        Some(read) => reader == if hints_active {
            DiscoveryReader::OwnedInTime(read)
        } else {
            DiscoveryReader::Owned(read)
        },
    }
}

}
