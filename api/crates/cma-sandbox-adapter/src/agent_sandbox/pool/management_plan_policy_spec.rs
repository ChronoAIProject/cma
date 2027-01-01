use vstd::string::StringSliceAdditionalSpecFns;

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

pub open spec fn current_pool_assignment_label_rule(
    observed: Option<&str>, required: &str, result: bool,
) -> bool {
    result <==> observed is Some && observed.unwrap()@ == required@
}

pub open spec fn pool_spec_layout_rule(
    full_home: bool, observed: Option<&str>, required: &str, result: bool,
) -> bool {
    !result <==> full_home && (observed is None || observed.unwrap()@ != required@)
}

pub open spec fn pool_spec_bytes_rule(bytes: usize, result: bool) -> bool {
    !result <==> bytes > 65_536
}

pub open spec fn pool_uri_prefix_has_no_whitespace(uri: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = uri.len() - rest.len();
    &&& 0 <= consumed <= uri.len()
    &&& rest =~= uri.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==> !(#[trigger] uri[i]).is_whitespace()
}

pub open spec fn pool_image_uri_whitespace_rule(uri: Seq<char>, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < uri.len() && (#[trigger] uri[i]).is_whitespace()
}

pub open spec fn pool_spec_fields_rule(fields: PoolSpecFields<'_>, result: bool) -> bool {
    !result <==> fields.repository.spec_bytes().len() == 0 || !fields.digest_valid
        || fields.uri.spec_bytes().len() > 2048 || pool_image_uri_whitespace_rule(fields.uri@, true)
        || fields.cpu_millis < 1 || fields.cpu_millis > 1_048_576
        || fields.memory_mib < 1 || fields.memory_mib > 1_048_576
        || !fields.storage_class_valid || (!fields.native_home && !fields.seed_name_valid)
}

pub open spec fn pool_definition_byte_bound(bytes: usize, result: bool) -> bool {
    !result <==> bytes > 131_072
}

}
