verus! {

pub open spec fn active_marker_query_rule(marker: ActiveMarker) -> bool {
    &&& marker.every@ == "$and"@
    &&& marker.either@ == "$or"@
    &&& marker.equal@ == "$eq"@
    &&& marker.later@ == "$gt"@
    &&& marker.type_of@ == "$type"@
    &&& marker.fallback@ == "$ifNull"@
    &&& marker.version.0@ == "version"@ && marker.version.1 == 1
    &&& marker.revision.0@ == "command_revision"@ && marker.revision.1@ == "$revision"@
    &&& marker.sequence.0@ == "operation_sequence"@ && marker.sequence.1@ == "missing"@
    &&& marker.parked.0@ == "parked"@ && marker.parked.1
    &&& marker.retry.0@ == "retry_after"@ && marker.retry.1@ == "$$NOW"@
}

pub open spec fn unchecked_park_query_rule(park: UncheckedPark) -> bool {
    &&& park.every@ == "$and"@
    &&& park.either@ == "$or"@
    &&& park.negate@ == "$not"@
    &&& park.equal@ == "$eq"@
    &&& park.different@ == "$ne"@
    &&& park.member@ == "$in"@
    &&& park.fallback@ == "$ifNull"@
    &&& park.parked.0@ == "parked"@ && park.parked.1
    &&& park.reason@ == "reason"@
    &&& park.reasons@[0]@ == "stop_response_runtime_replaced"@
    &&& park.reasons@[1]@ == "stop_response_turn_changed"@
    &&& park.reasons@[2]@ == "stop_response_source_settled"@
    &&& park.checked.0@ == "stop_response_failure_checked"@ && park.checked.1
    &&& park.recheck@ == "stop_response_recheck_reason"@
}

}
