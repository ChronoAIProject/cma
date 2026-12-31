verus! {

pub open spec fn agent_log_point_query(row_id: &str, snapshot: bool, plan: AgentPoint) -> bool {
    plan.identity.0@ == "_id"@
        && plan.identity.1@ == row_id@
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_legacy_point_query<F>(
    filter: F, id_only: bool, snapshot: bool, plan: LegacyPoint<F>,
) -> bool {
    plan.filter == filter
        && (if id_only {
            plan.projection matches Some((field, flag)) && field@ == "_id"@ && flag == 1
        } else {
            plan.projection.is_none()
        })
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_presence_query(snapshot: bool, plan: Presence) -> bool {
    plan.collation_locale@ == "simple"@
        && plan.omit.0@ == "_id"@ && plan.omit.1 == 0
        && plan.witness.0@ == "found"@ && plan.witness.1@ == "$literal"@ && plan.witness.2
        && plan.timeout_seconds == 5
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_captured_points_query<F>(filter: F, snapshot: bool, plan: Scan<F>) -> bool {
    plan.filter == filter
        && plan.sort.0@ == "seq"@ && plan.sort.1 == 1
        && plan.limit == 33 && plan.batch == Some(32u32)
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_preview_query<F, P, S, H>(
    filter: F, projection: P, sort: Option<S>, offset: u64, hint: Option<H>,
    plan: Preview<F, P, S, H>,
) -> bool {
    plan.filter == filter && plan.projection == projection
        && plan.sort == sort && plan.hint == hint
        && plan.skip == (if offset > 0 { Some(offset) } else { None })
        && plan.snapshot
}

pub open spec fn agent_log_legacy_scan_query(
    agent_id: &str, limit: i64, batch: Option<u32>, snapshot: bool, plan: Scan<(&str, &str)>,
) -> bool {
    plan.filter.0@ == "agent_id"@ && plan.filter.1@ == agent_id@
        && plan.sort.0@ == "seq"@ && plan.sort.1 == 1
        && plan.limit == limit && plan.batch == batch
        && plan.snapshot == snapshot
}

pub open spec fn agent_log_segment_rows_query(
    agent_id: &str, start: i64, end: i64, snapshot: bool, plan: SegmentRows,
) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && plan.sequence@ == "seq"@
        && plan.lower.0@ == "$gte"@ && plan.lower.1 == start
        && plan.upper.0@ == "$lte"@ && plan.upper.1 == end
        && plan.sort == 1 && plan.index@ == "agent_log_sequence"@
        && plan.limit == 10_129
        && plan.batch == 64 && plan.snapshot == snapshot
}

pub open spec fn agent_log_source_key_query(
    agent_id: &str, index: &str, snapshot: bool, plan: SourceKey,
) -> bool {
    plan.field@ == "agent_id"@ && plan.id@ == agent_id@
        && plan.suffix@ == "\0"@ && plan.index@ == index@
        && agent_log_presence_query(snapshot, plan.presence)
}

pub open spec fn agent_log_outside_range_query(
    agent_id: &str, last_seq: i64, snapshot: bool, plan: OutsideRange,
) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && plan.sequence@ == "seq"@ && plan.either@ == "$or"@
        && plan.below.0@ == "$lt"@ && plan.below.1 == 1
        && plan.above.0@ == "$gt"@ && plan.above.1 == last_seq
        && plan.index@ == "agent_log_sequence"@
        && agent_log_presence_query(snapshot, plan.presence)
}

}
