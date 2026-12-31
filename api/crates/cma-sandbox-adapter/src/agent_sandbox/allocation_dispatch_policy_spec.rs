verus! {

pub open spec fn allocation_observed_identity_rule(
    actual_name: &str, actual_namespace: Option<&str>, name: &str, namespace: &str,
    result: bool,
) -> bool {
    result <==> actual_name@ == name@ && match actual_namespace {
        Some(actual) => actual@ == namespace@,
        None => false,
    }
}

pub open spec fn allocation_observed_marker_rule(
    actual: Option<&str>, expected: &str, result: bool,
) -> bool {
    result <==> match actual { Some(actual) => actual@ == expected@, None => false }
}

pub open spec fn allocation_observed_uid_rule(value: Option<&str>, result: Option<&str>) -> bool {
    result == match value {
        Some(uid) if uid@.len() > 0 => Some(uid),
        _ => None,
    }
}

pub open spec fn allocation_observed_resource_version_rule(
    value: Option<&str>, result: Option<&str>,
) -> bool {
    result == match value {
        Some(version) if version@.len() > 0 && version@ != "0"@ => Some(version),
        _ => None,
    }
}

pub open spec fn allocation_observed_uid_matches_rule(
    expected: Option<&str>, actual: &str, result: bool,
) -> bool {
    result <==> match expected { Some(expected) => expected@ == actual@, None => true }
}

pub open spec fn allocation_terminal_refused_rule(
    disposition: CreateDisposition, result: bool,
) -> bool {
    result <==> disposition is Refused
}

}
