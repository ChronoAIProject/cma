verus! {

pub open spec fn sandbox_spec_digest_rule(
    actual: Option<&str>, expected: Option<&str>, result: bool,
) -> bool {
    result <==> match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual@ == expected@,
        _ => false,
    }
}

pub open spec fn legacy_sandbox_probe_fields_rule(
    actual_period: Option<u64>, desired_period: Option<u64>,
    actual_timeout_present: bool, desired_timeout: Option<u64>, result: Option<(bool, bool)>,
) -> bool {
    let period = actual_period == Some(2) && desired_period == Some(1);
    let timeout = !actual_timeout_present && desired_timeout == Some(5);
    match result {
        None => !period && !timeout,
        Some((change_period, change_timeout)) =>
            (period || timeout) && change_period == period && change_timeout == timeout,
    }
}

pub open spec fn sandbox_condition_matches(
    generation: i64,
    condition: (Option<&str>, Option<&str>, Option<i64>),
) -> bool {
    &&& condition.0.is_some() && condition.0.unwrap()@ == "Ready"@
    &&& condition.1.is_some() && condition.1.unwrap()@ == "True"@
    &&& condition.2 == Some(generation)
}

pub open spec fn sandbox_nonready_prefix(
    generation: i64,
    conditions: Seq<(Option<&str>, Option<&str>, Option<i64>)>,
    end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        !sandbox_condition_matches(generation, #[trigger] conditions[index])
}

pub open spec fn sandbox_conditions_ready_rule(
    generation: i64,
    conditions: Seq<(Option<&str>, Option<&str>, Option<i64>)>,
    result: bool,
) -> bool {
    result <==> generation > 0 && (exists |index: int| 0 <= index < conditions.len()
        && sandbox_condition_matches(generation, #[trigger] conditions[index]))
}

pub open spec fn sandbox_pod_labels_match(
    expected: (&str, &str, &str, &str, &str),
    observed: (Option<&str>, Option<&str>, Option<&str>),
) -> bool {
    &&& observed.0.is_some() && observed.0.unwrap()@ == expected.0@
    &&& observed.1.is_some() && observed.1.unwrap()@ == expected.1@
    &&& observed.2.is_some() && observed.2.unwrap()@ == expected.2@
}

pub open spec fn sandbox_controller_ref(
    name: &str,
    uid: &str,
    owner: (&str, &str, &str, &str, Option<bool>),
) -> bool {
    &&& owner.0@ == "agents.x-k8s.io/v1beta1"@
    &&& owner.1@ == "Sandbox"@
    &&& owner.2@ == name@
    &&& owner.3@ == uid@
    &&& owner.4 == Some(true)
}

pub open spec fn sandbox_unowned_prefix(
    name: &str,
    uid: &str,
    owners: Seq<(&str, &str, &str, &str, Option<bool>)>,
    end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        !sandbox_controller_ref(name, uid, #[trigger] owners[index])
}

pub open spec fn sandbox_pod_owner_rule(
    expected: (&str, &str, &str, &str, &str),
    observed: (Option<&str>, Option<&str>, Option<&str>),
    owners: Seq<(&str, &str, &str, &str, Option<bool>)>,
    result: bool,
) -> bool {
    result <==> sandbox_pod_labels_match(expected, observed)
        && (exists |index: int| 0 <= index < owners.len()
            && sandbox_controller_ref(expected.3, expected.4, #[trigger] owners[index]))
}

}
