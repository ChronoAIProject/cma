verus! {

pub open spec fn static_network_policy_identity_rule(
    actual_name: &str, name: &str, actual_namespace: Option<&str>, namespace: Option<&str>,
    deleting: bool, uid: Option<&str>, version: Option<&str>, owned: bool, result: bool,
) -> bool {
    let same_namespace = match (actual_namespace, namespace) {
        (Some(actual), Some(expected)) => actual@ == expected@,
        (None, None) => true,
        _ => false,
    };
    result <==> actual_name@ == name@ && same_namespace && !deleting && !owned
        && match (uid, version) {
            (Some(uid), Some(version)) => uid@.len() > 0 && version@.len() > 0,
            _ => false,
        }
}

pub open spec fn static_network_policy_value_rule(actual: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> match actual { Some(actual) => actual@ == expected@, None => false }
}

pub open spec fn static_network_policy_rules_match_rule(
    selector: bool, types: bool, ingress: bool, egress: bool, result: bool,
) -> bool {
    result <==> selector && types && ingress && egress
}


pub open spec fn static_network_policy_cached_identity_rule(
    actual_namespace: Option<&str>, namespace: &str, owner: Option<&str>,
    deployment: &str, controlled: bool, result: bool,
) -> bool {
    result <==> !controlled && match (actual_namespace, owner) {
        (Some(actual), Some(owner)) => actual@ == namespace@ && owner@ == deployment@,
        _ => false,
    }
}

pub open spec fn static_network_policy_cache_matches_rule(
    deleting: bool, ingress_equal: bool, egress_equal: bool, result: bool,
) -> bool {
    result <==> !deleting && ingress_equal && egress_equal
}

}
