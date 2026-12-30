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

pub open spec fn request_outcome_rule(status: u16, result: RequestOutcome) -> bool {
    let succeeded = 200 <= status < 400 || status == 101;
    let refused = 400 <= status < 500;
    (result is Succeeded) == succeeded && (result is Refused) == refused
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

}
