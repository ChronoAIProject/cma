verus! {

pub open spec fn retirement_route_rule(receiver: Option<RetirementReceiverFields<'_>>, result: RetirementRoute) -> bool {
    match result {
        RetirementRoute::Uid => receiver is Some && receiver->Some_0.container_id is None && receiver->Some_0.restart_count is None,
        RetirementRoute::Typed => receiver is Some && (receiver->Some_0.container_id is Some || receiver->Some_0.restart_count is Some),
        RetirementRoute::None => receiver is None,
    }
}

pub open spec fn retirement_receiver_matches_rule(
    observed: RetirementReceiverFields<'_>, expected: RetirementReceiverFields<'_>, result: bool,
) -> bool {
    let same_container = match (observed.container_id, expected.container_id) {
        (Some(observed), Some(expected)) => observed@ == expected@,
        (None, None) => true,
        _ => false,
    };
    result <==> observed.uid@ == expected.uid@ && observed.restart_count == expected.restart_count && same_container
}

pub open spec fn retirement_checks_rule(
    route: RetirementRoute, member_present: bool, suspended: bool, result: RetirementChecks,
) -> bool {
    result.member_uid == (member_present && route is Uid)
        && result.member_spec == (member_present && !(route is Uid))
        && result.member_version == (member_present && (suspended || route is Uid))
        && result.absent_pods == suspended
        && result.typed_receiver == (route is Typed)
}

pub open spec fn retirement_member_absence_rule(present: bool, result: bool) -> bool {
    result <==> !present
}

pub open spec fn retirement_legacy_scope_rule(request: Option<&str>, scope: &str, result: bool) -> bool {
    result <==> match request { Some(request) => request@ == scope@, None => true }
}

pub open spec fn retirement_probe_rule(deleting: bool, result: bool) -> bool {
    result == !deleting
}

pub open spec fn retirement_version_rule(version: Option<&str>, result: bool) -> bool {
    result == match version { Some(value) => value@.len() > 0, None => false }
}

pub open spec fn retirement_volume_absence_rule(native: bool, runtime_present: bool, result: bool) -> bool {
    result == (native && !runtime_present)
}

pub open spec fn retirement_identity_field_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result == match observed { Some(value) => value@ == expected@, None => false }
}

pub open spec fn retirement_identity_fields_rule(
    observed: (&str, Option<&str>, Option<&str>, Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str, &str, &str, &str),
    result: bool,
) -> bool {
    result == (observed.0@ == expected.0@
        && (match observed.1 { Some(value) => value@ == expected.1@, None => false })
        && (match observed.2 { Some(value) => value@ == expected.2@, None => false })
        && (match observed.3 { Some(value) => value@ == expected.3@, None => false })
        && (match observed.4 { Some(value) => value@ == expected.4@, None => false })
        && (match observed.5 { Some(value) => value@ == expected.4@, None => false }))
}

pub open spec fn retirement_socket_rule(bytes: Seq<u8>, result: Option<bool>) -> bool {
    result == if bytes.len() == 2 && bytes[1] == b'\n' {
        match bytes[0] { b'1' => Some(true), b'0' => Some(false), _ => None }
    } else {
        None
    }
}

pub open spec fn hosted_retirement_probe_rule(
    probe: Option<(RetirementReceiverFields<'_>, bool)>,
    expected: RetirementReceiverFields<'_>,
    result: Option<bool>,
) -> bool {
    result == match probe {
        Some((observed, unreachable)) if observed.uid@ == expected.uid@
            && observed.restart_count == expected.restart_count
            && (match (observed.container_id, expected.container_id) {
                (Some(observed), Some(expected)) => observed@ == expected@,
                (None, None) => true,
                _ => false,
            }) => Some(unreachable),
        _ => None,
    }
}

}
