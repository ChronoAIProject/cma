verus! {

pub open spec fn reconcile_value_matches_rule(actual: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> match actual { Some(actual) => actual@ == retained@, None => false }
}

pub open spec fn reconcile_claim_identity_rule(
    actual: Option<(&str, &str)>, name: &str, uid: &str, result: bool,
) -> bool {
    result <==> match actual {
        Some((actual_name, actual_uid)) => actual_name@ == name@ && actual_uid@ == uid@,
        None => false,
    }
}

pub open spec fn reconcile_published_plan_rule(
    previous_uid: Option<&str>, actual_uid: Option<&str>, actual_plan: Option<&str>,
    expected_plan: &str, result: bool,
) -> bool {
    result <==> (match (previous_uid, actual_uid) {
        (Some(previous), Some(actual)) => previous@ == actual@,
        (None, None) => true,
        _ => false,
    }) && (match actual_plan {
        Some(plan) => plan@ == expected_plan@,
        None => false,
    })
}

pub open spec fn reconcile_retained_identity_rule(
    name: &str, uid: &str, retained_name: &str, retained_uid: &str, result: bool,
) -> bool {
    result <==> name@ == retained_name@ && uid@ == retained_uid@
}

}
