verus! {

pub open spec fn agent_log_publication_read(
    agent_id: &str, incarnation: &str, revision: i64, index: &str, plan: Publication,
) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && plan.incarnation.0@ == "incarnation"@ && plan.incarnation.1@ == incarnation@
        && plan.revision.0@ == "head_revision"@ && plan.revision.1@ == "$lte"@
        && plan.revision.2 == revision && plan.direction == -1
        && plan.index@ == index@ && plan.limit == -2 && plan.batch == 2
        && plan.timeout_ms == 1000
}

pub open spec fn agent_log_active_tail_range(agent_id: &str, first: i64, last: i64, plan: TailFilter) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && plan.sequence@ == "seq"@
        && plan.lower.0@ == "$gte"@ && plan.lower.1 == first
        && plan.upper.0@ == "$lte"@ && plan.upper.1 == last
}

pub open spec fn agent_log_active_tail_read(
    agent_id: &str, first: i64, last: i64, with_witness: i64, snapshot: bool, plan: ActiveTail,
) -> bool {
    agent_log_active_tail_range(agent_id, first, last, plan.filter)
        && plan.order == 1 && plan.limit == with_witness && plan.batch == 64
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_captured_point_read(agent_id: &str, seq: i64, snapshot: bool, plan: Point) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && plan.sequence.0@ == "seq"@ && plan.sequence.1 == seq
        && plan.snapshot == snapshot
}

}
