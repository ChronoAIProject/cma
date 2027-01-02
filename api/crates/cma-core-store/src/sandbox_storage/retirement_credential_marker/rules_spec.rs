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

    pub open spec fn issuance_marker_result_rule(
        marker: IssuanceMarker, accounted: bool, result: Result<(), &str>,
    ) -> bool {
        let inactive = (marker is Missing)
            || marker == IssuanceMarker::Int32(0)
            || marker == IssuanceMarker::Int64(0);
        let active = marker matches IssuanceMarker::Int64(fence) && fence > 0;
        &&& (result == Ok(()) <==> (inactive || (active && accounted)))
        &&& (active && !accounted ==> (result matches Err(message)
            && message@ == "retirement credential issuance fence has no original intent"@))
        &&& (!inactive && !active ==> (result matches Err(message)
            && message@ == "invalid retirement credential issuance fence"@))
    }

    pub open spec fn retirement_mint_retained_value_rule<T>(raw: Option<(bool, T)>, lease: Option<T>) -> bool {
        let stored = raw matches Some((is_null, _)) && !is_null;
        &&& ((lease is Some) <==> stored)
        &&& (lease matches Some(value) ==> (raw matches Some((_, expected)) && value == expected))
    }

    pub open spec fn retirement_mint_predecessor_rule(
        current: Option<LeaseObservation<'_>>, operation: &str, fence: u64,
        plan: RetirementMintPredecessor,
    ) -> bool {
        let lease = current->0;
        let matched = current is Some && lease.id@ == operation@
            && (lease.kind is ProvisionSandbox || lease.kind is ClaimPreparedSandbox);
        &&& (matched ==> plan.write_fence == lease.fence)
        &&& (!matched ==> plan.write_fence == fence)
        &&& (plan.origin_matches <==> (matched && lease.origin == fence))
    }

    pub open spec fn retirement_mint_reads_payload_rule(expected: &str, key: &str, read: bool) -> bool {
        read == (expected@ == key@)
    }

    pub open spec fn retirement_mint_payload_rule(
        stored: Option<&str>, expected: &str, origin_matches: bool, prepared_document: bool,
        prepared: Option<bool>,
    ) -> bool {
        let matched = stored matches Some(key) && key@ == expected@;
        &&& ((prepared is None) <==> !matched)
        &&& (prepared matches Some(value) ==> (value <==> (origin_matches && prepared_document)))
    }
}
