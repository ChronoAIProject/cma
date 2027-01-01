verus! {

pub open spec fn pool_plan_scope_rule(
    retained: (&str, &str), current: (&str, &str), result: bool,
) -> bool {
    result <==> current.0@ == retained.0@ && current.1@ == retained.1@
}

pub open spec fn pool_plan_authority_rule(
    matches_scope: bool, rebuilt_matches: Option<bool>, result: bool,
) -> bool {
    !result <==> !matches_scope || rebuilt_matches != Some(true)
}

pub open spec fn pool_cold_authority_rule(
    spec_matches: bool,
    policy_matches: bool,
    expected_template: Option<&str>,
    observed_template: &str,
    result: bool,
) -> bool {
    result <==> spec_matches && policy_matches
        && match expected_template {
            Some(expected) => observed_template@ == expected@,
            None => observed_template@.len() == 0,
        }
}

pub open spec fn pool_retained_binding_rule(
    retained: (&str, &str, &str),
    expected: (&str, &str, &str),
    uids: (&str, &str),
    result: bool,
) -> bool {
    !result <==> retained.0@ != expected.0@ || retained.1@ != expected.1@
        || retained.2@ != expected.2@ || uids.0@.len() == 0 || uids.1@.len() == 0
}

pub open spec fn recorded_pool_image_admission_rule(
    contract: Option<&str>, bootstrap: Option<&str>, result: RecordedPoolImageAdmission,
) -> bool {
    if contract is Some && contract.unwrap()@ == "3"@ {
        if bootstrap is Some && bootstrap.unwrap()@ == "1"@ {
            result == RecordedPoolImageAdmission::AcceptHistorical
        } else {
            result == RecordedPoolImageAdmission::RefuseHistorical
        }
    } else {
        result == RecordedPoolImageAdmission::CheckCurrent
    }
}

pub open spec fn pool_definition_byte_bound(bytes: usize, result: bool) -> bool {
    !result <==> bytes > 131_072
}

}
