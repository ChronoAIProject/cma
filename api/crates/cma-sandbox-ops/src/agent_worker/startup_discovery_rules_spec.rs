verus! {

pub open spec fn startup_discovery_lane_rule(index: usize, result: (AgentDiscoveryLane, usize, bool)) -> bool {
    (result.0 == AgentDiscoveryLane::Control <==> index % 3 == 0)
        && (result.0 == AgentDiscoveryLane::Startup <==> index % 3 == 1)
        && (result.0 == AgentDiscoveryLane::Skill <==> index % 3 == 2)
        && result.1 == (index as int + 1) % 3
        && result.2 == (index < 2)
}

pub open spec fn startup_discovery_scope_rule(
    stored: Option<(&str, u32, u64)>, current: (&str, u32, u64), result: bool,
) -> bool {
    result == (stored is Some
        && (stored->Some_0.0@, stored->Some_0.1, stored->Some_0.2) == (current.0@, current.1, current.2))
}

pub open spec fn startup_discovery_page_rule(placed: &[bool], limit: u16, result: bool) -> bool {
    result == (placed@.len() <= limit && forall|i: int| 0 <= i < placed@.len() ==> placed@[i])
}

pub open spec fn startup_discovery_probe_rule(parents: &[&str], expected: &str, result: bool) -> bool {
    result == (forall|i: int| 0 <= i < parents@.len() ==> (#[trigger] parents@[i])@ == expected@)
}

pub open spec fn startup_discovery_cursor_rule(
    revision: u64,
    prior: Option<(&[u8], &[u8])>,
    following: Option<(u64, &[u8], &[u8])>,
    result: bool,
) -> bool {
    result == match following {
        None => true,
        Some((observed, time, id)) => observed == revision && match prior {
            None => true,
            Some((before_time, before_id)) => if before_time@ =~= time@ {
                crate::provenance_backfill_rules::provenance_cursor_order_rule(before_id, id, true)
            } else {
                crate::provenance_backfill_rules::provenance_cursor_order_rule(before_time, time, true)
            },
        },
    }
}

pub open spec fn startup_discovery_remaining_rule(limit: u16, probes: usize, result: u16) -> bool {
    result as int == if probes < limit { limit as int - probes as int } else { 0 }
}

pub open spec fn startup_discovery_limit_rule(limit: u16, maximum: u16, result: bool) -> bool {
    result == (1 <= limit <= maximum)
}

pub open spec fn startup_discovery_scope_present_rule(buckets: &[u16], result: bool) -> bool {
    result == (buckets@.len() > 0)
}

pub open spec fn startup_discovery_ordinary_cursor_rule(directed: bool, result: bool) -> bool {
    result == !directed
}

pub open spec fn startup_discovery_page_cursor_rule(
    placed: &[bool], limit: u16, revision: u64, prior: Option<(&[u8], &[u8])>,
    following: Option<(u64, &[u8], &[u8])>, result: bool,
) -> bool {
    result == (startup_discovery_page_rule(placed, limit, true)
        && startup_discovery_cursor_rule(revision, prior, following, true))
}

}
