verus! {

pub open spec fn cold_home_marker_identity(identity: &ColdHomeMarkerIdentity<'_>) -> (Seq<char>, i64, Seq<char>, i64, Seq<char>) {
    (identity.operation@, identity.originating_fence, identity.allocation@,
        identity.runtime_generation, identity.request_digest@)
}

pub open spec fn cold_home_marker_result(
    expected: &ColdHomeMarkerIdentity<'_>, observed: &ObservedColdHomeMarker<'_>, marker: ColdHomeMarker,
) -> bool {
    let same = cold_home_marker_identity(expected) == cold_home_marker_identity(&observed.identity);
    let single_send = observed.single_send matches Some(enabled) && enabled;
    &&& (marker is Legacy <==> same && observed.fields == 5 && observed.single_send is None)
    &&& (marker is SingleSend <==> same && observed.fields == 6 && single_send)
}

}
