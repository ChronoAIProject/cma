verus! {

pub open spec fn metric_list_allowed_rule(zero_list: bool, result: bool) -> bool {
    result <==> !zero_list
}

pub open spec fn metric_nonempty_rule(value: Option<&str>, result: bool) -> bool {
    result <==> value.is_some() && value.unwrap()@.len() > 0
}

pub open spec fn metric_exact_text_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == expected@
}

pub open spec fn metric_assignment_rule(
    sandbox: Option<&str>, expected_sandbox: &str,
    generation: Option<&str>, expected_generation: &str, result: bool,
) -> bool {
    result <==> {
        &&& sandbox.is_some() && sandbox.unwrap()@ == expected_sandbox@
        &&& generation.is_some() && generation.unwrap()@ == expected_generation@
        &&& expected_generation@ != "0"@
    }
}

pub open spec fn metric_incarnation_rule(container_id: Option<&str>, restart_count: Option<i32>, result: bool) -> bool {
    result <==> restart_count.is_some() && container_id.is_some() && container_id.unwrap()@.len() > 0
}

pub open spec fn metric_single_runtime_rule(count: usize, first: Option<&str>, result: bool) -> bool {
    result <==> count == 1 && first.is_some() && first.unwrap()@ == "runtime"@
}

pub open spec fn metric_home_name_rule(name: &str, result: bool) -> bool {
    result <==> name@ == "home"@
}

pub open spec fn metric_home_volume_rule(name: &str, claim: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> name@ == "home"@ && claim.is_some() && claim.unwrap()@ == expected@
}

pub open spec fn metric_sandbox_owner_rule(
    count: usize, kind: &str, api: &str, controller: Option<bool>, result: bool,
) -> bool {
    result <==> count == 1 && kind@ == "Sandbox"@ && api@ == "agents.x-k8s.io/v1beta1"@ && controller == Some(true)
}

pub open spec fn metric_pvc_scope_rule(
    namespace: Option<&str>, expected_namespace: &str,
    uid: &str, expected_uid: &str, name: &str, expected_name: &str, result: bool,
) -> bool {
    result <==> {
        &&& namespace.is_some() && namespace.unwrap()@ == expected_namespace@
        &&& uid@ == expected_uid@
        &&& name@ == expected_name@
    }
}

pub open spec fn metric_positive_finite_rule(bits: u64, result: bool) -> bool {
    result <==> 1 <= bits <= 0x7fef_ffff_ffff_ffff
}

pub open spec fn metric_runtime_outcome_rule<T, E, D>(
    previous: Option<T>, observed: Option<Result<Result<T, E>, D>>, result: Option<T>,
) -> bool {
    match observed {
        None => result == previous,
        Some(Ok(Ok(runtime))) => result == Some(runtime),
        _ => result.is_none(),
    }
}

pub open spec fn metric_candidate_outcome_rule<T, E>(observed: Result<T, E>, result: (Option<T>, u64)) -> bool {
    match observed {
        Ok(candidate) => result.0 == Some(candidate) && result.1 == 0,
        Err(_) => result.0.is_none() && result.1 == 1,
    }
}

pub open spec fn metric_quantity_scale_rule(value: Seq<u8>, result: (usize, u64, u64)) -> bool {
    let len = value.len() as int;
    let (suffix_length, numerator, denominator): (int, int, int) =
        if len >= 2 && value[len - 2] == 75 && value[len - 1] == 105 { (2, 1_024, 1) }
        else if len >= 2 && value[len - 2] == 77 && value[len - 1] == 105 { (2, 1_048_576, 1) }
        else if len >= 2 && value[len - 2] == 71 && value[len - 1] == 105 { (2, 1_073_741_824, 1) }
        else if len >= 2 && value[len - 2] == 84 && value[len - 1] == 105 { (2, 1_099_511_627_776, 1) }
        else if len >= 1 && value[len - 1] == 109 { (1, 1, 1_000) }
        else if len >= 1 && value[len - 1] == 107 { (1, 1_000, 1) }
        else if len >= 1 && value[len - 1] == 77 { (1, 1_000_000, 1) }
        else if len >= 1 && value[len - 1] == 71 { (1, 1_000_000_000, 1) }
        else { (0, 1, 1) };
    &&& result.0 == len - suffix_length
    &&& result.1 == numerator
    &&& result.2 == denominator
}

}
