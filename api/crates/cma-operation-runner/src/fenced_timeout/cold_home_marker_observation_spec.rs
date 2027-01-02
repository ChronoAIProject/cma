use super::cold_home_marker_rules::cold_home_marker_result;

verus! {

pub open spec fn cold_home_marker_fields_result<'a, E>(
    operation: Result<&'a str, E>, originating_fence: Result<i64, E>, allocation: Result<&'a str, E>,
    runtime_generation: Result<i64, E>, request_digest: Result<&'a str, E>, result: Option<ColdHomeMarkerIdentity<'a>>,
) -> bool {
    match (operation, originating_fence, allocation, runtime_generation, request_digest) {
        (Ok(op), Ok(fence), Ok(id), Ok(generation), Ok(digest)) =>
            result matches Some(identity) && identity.operation@ == op@ && identity.originating_fence == fence
                && identity.allocation@ == id@ && identity.runtime_generation == generation && identity.request_digest@ == digest@,
        _ => result is None,
    }
}

pub open spec fn cold_home_marker_observation_result(
    expected: Option<ColdHomeMarkerIdentity<'_>>, retained: Option<ColdHomeMarkerIdentity<'_>>,
    fields: usize, single_send: Option<Result<bool, ()>>, result: ColdHomeMarker,
) -> bool {
    match (expected, retained, single_send) {
        (Some(expected), Some(identity), None) =>
            cold_home_marker_result(&expected, &ObservedColdHomeMarker { identity, fields, single_send: None }, result),
        (Some(expected), Some(identity), Some(Ok(value))) =>
            cold_home_marker_result(&expected, &ObservedColdHomeMarker { identity, fields, single_send: Some(value) }, result),
        _ => result is Other,
    }
}

}
