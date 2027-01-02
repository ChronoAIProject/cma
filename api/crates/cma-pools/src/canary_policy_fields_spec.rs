verus! {

pub open spec fn canary_lane_name_rule(lane: CanaryLane, name: &str) -> bool {
    &&& (lane is Agent <==> name@ == "agent"@)
    &&& (lane is DebianDesktop <==> name@ == "debian_desktop"@)
}

pub open spec fn canary_policy_id_rule(kind: CanaryPolicyKind, id: &str) -> bool {
    &&& (kind is Fresh <==> id@ == "runtime_canary_policy_v1"@)
    &&& (kind is Retained <==> id@ == "retained_runtime_canary_policy_v1"@)
}

pub open spec fn canary_policy_authority_rule(
    expected: &CanaryPolicyAuthority<'_>,
    stored: &CanaryPolicyObservation<'_>,
    answer: bool,
) -> bool {
    answer <==> {
        &&& stored.id matches Some(id) && canary_policy_id_rule(expected.kind, id)
        &&& stored.schema_version == Some(expected.schema_version)
        &&& stored.revision == Some(expected.revision)
        &&& stored.open == Some(true)
        &&& stored.catalog_sha256 matches Some(catalog) && catalog@ == expected.catalog_sha256@
        &&& stored.owner_scope_sha256 matches Some(scope) && scope@ == expected.owner_scope_sha256@
    }
}

}
