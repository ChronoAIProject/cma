verus! {
    pub open spec fn issuance_marker_rule(
        marker: IssuanceMarker, accounted: bool, decision: IssuanceMarkerDecision,
    ) -> bool {
        let inactive = (marker is Missing)
            || marker == IssuanceMarker::Int32(0)
            || marker == IssuanceMarker::Int64(0);
        let active = marker matches IssuanceMarker::Int64(fence) && fence > 0;
        &&& ((decision is Allow) <==> (inactive || (active && accounted)))
        &&& ((decision is MissingOriginalIntent) <==> (active && !accounted))
    }
}
