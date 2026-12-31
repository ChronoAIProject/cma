use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn published_receipt_rule(observed: Option<(&str, &str, &str, &str, &str)>, expected: (&str, &str, &str, &str, &str), result: bool) -> bool {
    result <==> (observed is Some && observed->Some_0.0@ == expected.0@ && observed->Some_0.1@ == expected.1@ && observed->Some_0.2@ == expected.2@ && observed->Some_0.3@ == expected.3@ && observed->Some_0.4@ == expected.4@)
}

pub open spec fn proof_optional_rule(published: bool, pending: Option<(u64, u64)>, result: bool) -> bool {
    result <==> (!(!published || pending is Some))
}

pub open spec fn replay_authorized_rule(published: bool, predecessor: bool, result: bool) -> bool {
    result <==> (!(!published && !predecessor))
}

pub open spec fn reservation_needed_rule(comparison: Option<&str>, reserved: bool, result: bool) -> bool {
    result <==> (comparison is Some ==> reserved)
}

pub open spec fn terminal_evidence_rule(retryable: Option<bool>, result: bool) -> bool {
    result <==> (retryable == Some(false))
}

pub open spec fn previous_unavailable_rule(code: &str, result: bool) -> bool {
    result <==> (code@ == "skill_unavailable"@)
}

pub open spec fn retry_budget_rule(before: bool, retryable: Option<bool>, result: bool) -> bool {
    result <==> (before && retryable == Some(true))
}

pub open spec fn discard_previous_rule(retain: bool, identity: Option<(u64, u64)>, result: bool) -> bool {
    result <==> (!(retain || identity is None))
}

pub open spec fn archive_member_rule(observed: Option<Option<&str>>, expected: Option<&str>, result: bool) -> bool {
    result <==> (observed is Some && (observed->Some_0 is Some <==> expected is Some) && (expected is Some ==> observed->Some_0->Some_0@ == expected->Some_0@))
}

pub open spec fn retain_extras_rule(observed: usize, expected: usize, result: bool) -> bool {
    result <==> (!(observed == expected))
}

pub open spec fn comparison_path_rule(length: usize, separators: usize, result: bool) -> bool {
    result <==> (!(length > 4096 || separators > 64))
}

pub open spec fn root_marker_rule(length: usize, name: &str, marker: &str, result: bool) -> bool {
    result <==> (length == 0 && name@ == marker@)
}

pub open spec fn file_unchanged_rule(before: (u64, i64, i64, i64, i64), after: (u64, i64, i64, i64, i64), result: bool) -> bool {
    result <==> (before == after)
}
}
