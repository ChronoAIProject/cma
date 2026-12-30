verus! {
    pub open spec fn issuance_marker_rule(
        marker: IssuanceMarker, accounted: bool, result: Result<(), IssuanceMarkerRefusal>,
    ) -> bool {
        let empty = marker is Missing || marker == IssuanceMarker::Int32(0)
            || marker == IssuanceMarker::Int64(0);
        let active = match marker {
            IssuanceMarker::Int64(fence) => fence > 0,
            _ => false,
        };
        &&& ((result is Ok) <==> (empty || (active && accounted)))
        &&& ((result == Err(IssuanceMarkerRefusal::MissingOriginalIntent)) <==> (active && !accounted))
    }
}
