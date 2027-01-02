verus! {

pub open spec fn prepared_target_readback_rule(
    id: &str, schema: i64, count: PreparedTargetCount, observed: &PreparedTargetReadback<'_>,
    result: Option<i64>,
) -> bool {
    let identity_ok = (observed.id matches Some(stored) && stored@ == id@)
        && (observed.kind matches Some(kind) && kind@ == "target"@)
        && observed.schema == Some(schema)
        && observed.same_bson_plan;
    let count_ok = observed.target matches Some(n) && (
        (count matches PreparedTargetCount::Exact(expected) && n as int == expected as int)
        || (count is Capacity && 0 < n <= i32::MAX as i64)
    );
    &&& (result is Some) <==> identity_ok && count_ok
    &&& result is Some ==> result == observed.target
}

pub open spec fn prepared_target_document_id_rule(lane: WarmPoolLane, id: &str) -> bool {
    &&& (lane is Agent <==> id@ == "target"@)
    &&& (lane is Machine <==> id@ == "machine-target"@)
}

}
