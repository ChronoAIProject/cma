use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn request_action_rule(method: &str, path: &str, receipt: &str, result: RequestAction) -> bool {
    let auth = super::provider_keys::key_prefix_at(
        path.spec_bytes(), 0, seq![b'/', b'a', b'u', b't', b'h', b'/'],
    ) && path@ != "/auth/session"@;
    let post_read = set![
        "/api/v1/profile-authoring/repositories/resolve"@,
        "/api/v1/admin/usage/metrics/options"@,
        receipt@,
    ].contains(path@);
    let create = method@ == "POST"@ && !post_read;
    let update = set!["PUT"@, "PATCH"@].contains(method@);
    let delete = method@ == "DELETE"@;
    match result {
        RequestAction::Authenticate => auth,
        RequestAction::Create => !auth && create,
        RequestAction::Update => !auth && update,
        RequestAction::Delete => !auth && delete,
        RequestAction::Read => !(auth || create || update || delete),
    }
}

pub open spec fn request_outcome_rule(status: u16, outcome: RequestOutcome) -> bool {
    let succeeded = status == 101 || 200 <= status < 400;
    let refused = 400 <= status < 500;
    match outcome {
        RequestOutcome::Succeeded => succeeded,
        RequestOutcome::Refused(code) => refused && code == status,
        RequestOutcome::Failed(code) => !succeeded && !refused && code == status,
    }
}

pub open spec fn request_route_rule(route: Option<&str>, result: &str) -> bool {
    match route {
        Some(original) => result@ == original@,
        None => result@ == "unknown"@,
    }
}

pub open spec fn request_write_rule<T>(retained: bool, sink: Option<T>, method: &str, result: Option<RequestWrite<T>>) -> bool {
    let carries_detail = set!["GET"@, "HEAD"@, "POST"@, "PUT"@, "PATCH"@, "DELETE"@].contains(method@);
    match result {
        None => !retained,
        Some(write) => retained && write.sink == sink && write.details == carries_detail,
    }
}

pub open spec fn request_exclusion_rule(route: &str, lookup: &str, result: bool) -> bool {
    result == set!["/livez"@, "/ready"@, "/readyz"@, lookup@, "/api/v1/account/deletion"@].contains(route@)
}

pub open spec fn usage_view_probe_rule(method: &str, route: Option<&str>, status: u16, marked: bool, result: bool) -> bool {
    let view = set![
        ("GET"@, "/api/v1/admin/usage/metrics/view"@),
        ("GET"@, "/api/v1/usage/metrics/view"@),
        ("POST"@, "/api/v1/admin/usage/metrics/initial/view"@),
        ("POST"@, "/api/v1/usage/metrics/initial/view"@),
    ];
    result == (status == 501 && marked && match route {
        Some(route) => view.contains((method@, route@)),
        None => false,
    })
}

pub open spec fn audit_resource_prefix(parent: &str, parameter: &str) -> Option<Seq<u8>> {
    let agent = parent@ == "agents"@ && set!["{id}"@, "{agent_id}"@].contains(parameter@);
    let sandbox = parent@ == "sandboxes"@ && set!["{id}"@, "{sandbox_id}"@].contains(parameter@);
    let workspace = parent@ == "workspaces"@ && set!["{id}"@, "{workspace_id}"@].contains(parameter@);
    if agent {
        Some(seq![b'a', b'g', b't', b'_'])
    } else if sandbox {
        Some(seq![b's', b'b', b'x', b'_'])
    } else if workspace {
        Some(seq![b'w', b'k', b's', b'_'])
    } else {
        None
    }
}

pub open spec fn audit_target_prefix_rule(parent: &str, parameter: &str, result: Option<[u8; 4]>) -> bool {
    audit_resource_prefix(parent, parameter) == match result {
        Some(prefix) => Some(prefix@),
        None => None,
    }
}

pub open spec fn audit_target_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn audit_target_value_rule(value: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == (value.len() == 36
        && super::provider_keys::key_prefix_at(value, 0, prefix)
        && forall |i: int| 4 <= i < value.len() ==> audit_target_hex_byte(#[trigger] value[i]))
}


pub open spec fn audit_target_candidate(segments: Seq<(&str, &str)>, i: int) -> bool {
    &&& 1 <= i < segments.len()
    &&& match audit_resource_prefix(segments[i - 1].0, segments[i].0) {
        Some(prefix) => audit_target_value_rule(segments[i].1.spec_bytes(), prefix, true),
        None => false,
    }
}

pub open spec fn audit_target_first_rule(segments: Seq<(&str, &str)>, selected: Option<usize>) -> bool {
    match selected {
        Some(index) => audit_target_candidate(segments, index as int)
            && forall |i: int| i < index ==> !audit_target_candidate(segments, i),
        None => forall |i: int| !audit_target_candidate(segments, i),
    }
}

pub open spec fn retained_activity_action_rule(classified: RequestAction, action: ActivityAction) -> bool {
    match action {
        ActivityAction::Authenticate => classified is Authenticate,
        ActivityAction::Read => classified is Read,
        ActivityAction::Create => classified is Create,
        ActivityAction::Update => classified is Update,
        ActivityAction::Delete => classified is Delete,
        _ => false,
    }
}


}
