verus! {

pub open spec fn pool_selection_canary_rule(
    canary: bool, native_home: bool, full_home: bool, result: bool,
) -> bool {
    result <==> (canary ==> native_home && full_home)
}

pub open spec fn pool_selection_request_rule(
    sandbox: &str, home_sandbox: &str, volume_count: usize, result: bool,
) -> bool {
    result <==> sandbox@ == home_sandbox@ && volume_count == 0
}

pub open spec fn pool_selection_ready_rule(
    identity: (bool, bool), readiness: (bool, u32, u32), result: bool,
) -> bool {
    !result <==> !identity.0 || !identity.1 || !readiness.0 || readiness.1 == 0 || readiness.2 == 0
}

pub open spec fn pool_selection_resource_matches(value: Option<&str>, expected: &str) -> bool {
    match value {
        Some(text) => text@ == expected@,
        None => false,
    }
}

pub open spec fn pool_selection_legacy_rule(
    candidate: (bool, &str, &str),
    resources: (Option<&str>, &str, Option<&str>, &str),
    policies: (bool, bool),
    readiness: (bool, u32, u32),
    result: bool,
) -> bool {
    result <==> !candidate.0
        && candidate.1@ == candidate.2@
        && pool_selection_resource_matches(resources.0, resources.1)
        && pool_selection_resource_matches(resources.2, resources.3)
        && policies.0 && policies.1
        && readiness.0 && readiness.1 > 0 && readiness.2 > 0
}

pub open spec fn pool_selection_image_rule(requested: &str, admitted: &str, result: bool) -> bool {
    !result <==> requested@ != admitted@
}

pub open spec fn pool_missing_cold_rule(reflector_present: bool, canary: bool, result: bool) -> bool {
    !result <==> reflector_present && !canary
}

}
