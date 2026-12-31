verus! {

pub open spec fn diagnostic_optional_text_view(value: Option<&String>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn diagnostic_optional_number_view(value: Option<u64>) -> Option<int> {
    match value {
        Some(number) => Some(number as int),
        None => None,
    }
}

pub open spec fn diagnostic_optional_restart_view(value: Option<i32>) -> Option<int> {
    match value {
        Some(number) => Some(number as int),
        None => None,
    }
}

pub open spec fn diagnostic_optional_text_equal_rule(left: Option<&String>, right: Option<&String>, result: bool) -> bool {
    result <==> diagnostic_optional_text_view(left) == diagnostic_optional_text_view(right)
}

pub open spec fn diagnostic_optional_number_equal_rule(left: Option<u64>, right: Option<u64>, result: bool) -> bool {
    result <==> diagnostic_optional_number_view(left) == diagnostic_optional_number_view(right)
}

pub open spec fn diagnostic_optional_restart_equal_rule(left: Option<i32>, right: Option<i32>, result: bool) -> bool {
    result <==> diagnostic_optional_restart_view(left) == diagnostic_optional_restart_view(right)
}

pub open spec fn diagnostic_names(value: &DiagnosticBinding<'_>) -> Seq<Seq<char>> {
    seq![
        value.id@,
        value.deployment@,
        value.cluster@,
        value.namespace@,
        value.native_sandbox_uid@,
        value.claim_uid@,
        value.sandbox_id@,
        value.owner_subject@,
        value.volume_name@,
        value.volume_uid@,
    ]
}

pub open spec fn diagnostic_incarnation(value: &DiagnosticBinding<'_>) -> Seq<Option<Seq<char>>> {
    seq![
        diagnostic_optional_text_view(value.pod_name),
        diagnostic_optional_text_view(value.pod_uid),
        diagnostic_optional_text_view(value.runtime_container_id),
    ]
}

pub open spec fn diagnostic_metadata(value: &DiagnosticBinding<'_>) -> Seq<int> {
    seq![
        value.schema_version as int,
        value.revision as int,
        value.proof_version as int,
        if value.compute { 1int } else { 0int },
        if value.verified { 1int } else { 0int },
    ]
}

pub open spec fn diagnostic_optional_metadata(value: &DiagnosticBinding<'_>) -> Seq<Option<int>> {
    seq![
        diagnostic_optional_restart_view(value.restart_count),
        diagnostic_optional_number_view(value.runtime_generation),
        diagnostic_optional_number_view(value.valid_until),
    ]
}

pub open spec fn same_normalized_binding(
    left: &DiagnosticBinding<'_>, right: &DiagnosticBinding<'_>,
) -> bool {
    &&& diagnostic_names(left) =~= diagnostic_names(right)
    &&& diagnostic_incarnation(left) =~= diagnostic_incarnation(right)
    &&& diagnostic_metadata(left) =~= diagnostic_metadata(right)
    &&& diagnostic_optional_metadata(left) =~= diagnostic_optional_metadata(right)
    &&& super::diagnostic_freshness::option_binary64_equal_rule(left.cpu_limit, right.cpu_limit, true)
    &&& super::diagnostic_freshness::option_binary64_equal_rule(left.memory_limit, right.memory_limit, true)
}

pub open spec fn diagnostic_start_rule(
    prior: Option<&DiagnosticBinding<'_>>, incoming: &DiagnosticBinding<'_>, result: u64,
) -> bool {
    let retained = match prior {
        Some(binding) => same_normalized_binding(binding, incoming)
            && (incoming.observed_at as int) <= binding.observed_at as int + 90,
        None => false,
    };
    &&& (!retained ==> result == incoming.valid_from)
    &&& (retained ==> result == prior.unwrap().valid_from)
}

}
