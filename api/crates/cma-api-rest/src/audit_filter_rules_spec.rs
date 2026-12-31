verus! {

pub open spec fn audit_filter_query_rule(input: ActivityQuery,result: ActivityQuery) -> bool {
    &&& result.limit == 50
    &&& result.cursor.is_none()
    &&& result.actor == input.actor
    &&& result.action == input.action
    &&& result.result == input.result
    &&& result.channel == input.channel
    &&& result.recorded_from == input.recorded_from
    &&& result.recorded_before == input.recorded_before
    &&& result.exclude_successful_reads == input.exclude_successful_reads
    &&& result.requests_only == input.requests_only
}

}
