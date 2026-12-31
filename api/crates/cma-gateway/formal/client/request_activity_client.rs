use cma_gateway::request_activity::*;
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_request_action(path: &str) {
    let auth = request_action("DELETE", "/auth/logout", "/auth/logout");
    let session = request_action("POST", "/auth/session", "/receipt");
    let receipt = request_action("POST", "/receipt", "/receipt");
    let update = request_action("PATCH", "/resource", "/receipt");
    let extension = request_action("OPTIONS", "/resource", "/receipt");
    let delete = request_action("DELETE", "/resource", "/receipt");
    let possible_delete = request_action("DELETE", path, "/receipt");
    proof {
        reveal_strlit("/auth/logout");
        reveal_strlit("/auth/session");
        reveal_strlit("/receipt");
        reveal_strlit("/resource");
        assert(is_ascii("/auth/logout"));
        is_ascii_spec_bytes("/auth/logout");
        assert(is_ascii("/receipt"));
        is_ascii_spec_bytes("/receipt");
        assert(is_ascii("/resource"));
        is_ascii_spec_bytes("/resource");
        assert("/auth/logout".spec_bytes().subrange(0, 6) =~= seq![b'/', b'a', b'u', b't', b'h', b'/']);
    }
    assert(auth is Authenticate && session is Create && receipt is Read && update is Update && extension is Read && delete is Delete && ((possible_delete is Authenticate) || (possible_delete is Delete))); // checks request_action_rule with request_activity_cases::check_request_action in request_activity::request_activity_classifies_the_exact_method_and_route
}

pub fn check_request_outcome(status: u16) {
    let actual = request_outcome(status);
    let switching = request_outcome(101);
    let redirect = request_outcome(399);
    let refused = request_outcome(400);
    let failed = request_outcome(500);
    let ghost exact_ranges = ((actual is Refused) == (400 <= status < 500))
        && ((actual is Succeeded) == (status == 101 || 200 <= status < 400));
    let ghost exact_examples = switching is Succeeded && redirect is Succeeded
        && refused == RequestOutcome::Refused(400) && failed == RequestOutcome::Failed(500);
    let ghost exact_status = match actual {
        RequestOutcome::Refused(code) | RequestOutcome::Failed(code) => code == status,
        RequestOutcome::Succeeded => true,
    };
    assert(exact_ranges && exact_examples && exact_status); // checks request_outcome_rule with request_activity_cases::check_request_outcome in request_activity::request_activity_preserves_the_exact_status_evidence
}

pub fn check_request_route(route: &str) {
    let retained = request_route(Some(route));
    let absent = request_route(None);
    let empty = request_route(Some(""));
    assert(retained@ == route@ && absent@ == "unknown"@ && empty@ == ""@); // checks request_route_rule with request_activity_cases::check_request_route in request_activity::request_activity_writes_the_captured_record_to_only_one_destination
}

pub fn check_request_write(method: &str) {
    let discarded = request_write(false, Some(7u8), method);
    let enqueue = request_write(true, Some(7u8), "POST");
    let record = request_write(true, None::<u8>, "OPTIONS");
    let unknown = request_write(true, Some(7u8), "OPTIONS");
    proof {
        reveal_strlit("OPTIONS");
        reveal_strlit("GET");
        reveal_strlit("HEAD");
        reveal_strlit("POST");
        reveal_strlit("PUT");
        reveal_strlit("PATCH");
        reveal_strlit("DELETE");
    }
    assert(discarded is None && enqueue == Some(RequestWrite { sink: Some(7u8), details: true }) && record == Some(RequestWrite { sink: None, details: false }) && unknown == Some(RequestWrite { sink: Some(7u8), details: false })); // checks request_write_rule with request_activity_cases::check_request_write in request_activity::request_activity_writes_the_captured_record_to_only_one_destination
}

pub fn check_request_exclusion(path: &str, lookup: &str) {
    let excluded = request_excluded(path, lookup);
    let creation = request_excluded(lookup, lookup);
    let health = request_excluded("/livez", "/lookup");
    let readiness = request_excluded("/ready", "/lookup");
    let readiness_alias = request_excluded("/readyz", "/lookup");
    let deletion = request_excluded("/api/v1/account/deletion", "/lookup");
    let adjacent = request_excluded("/api/v1/account/deletion/", "/lookup");
    proof {
        reveal_strlit("/livez");
        reveal_strlit("/ready");
        reveal_strlit("/readyz");
        reveal_strlit("/lookup");
        reveal_strlit("/api/v1/account/deletion");
        reveal_strlit("/api/v1/account/deletion/");
    }
    let ghost expected = path@ == lookup@ || path@ == "/livez"@ || path@ == "/ready"@
        || path@ == "/readyz"@ || path@ == "/api/v1/account/deletion"@;
    assert(excluded == expected && creation && health && readiness && readiness_alias && deletion && !adjacent); // checks request_exclusion_rule with request_activity_cases::check_request_exclusion in request_activity::request_activity_excludes_only_exact_routes_and_typed_views
}

pub fn check_usage_view_probe(status: u16, marked: bool) {
    let public = usage_view_probe("GET", Some("/api/v1/usage/metrics/view"), status, marked);
    let admin = usage_view_probe("POST", Some("/api/v1/admin/usage/metrics/initial/view"), status, marked);
    let public_post = usage_view_probe("POST", Some("/api/v1/usage/metrics/initial/view"), 501, true);
    let admin_get = usage_view_probe("GET", Some("/api/v1/admin/usage/metrics/view"), 501, true);
    let missing_mark = usage_view_probe("GET", Some("/api/v1/usage/metrics/view"), 501, false);
    let wrong_status = usage_view_probe("GET", Some("/api/v1/usage/metrics/view"), 503, true);
    let other_method = usage_view_probe("HEAD", Some("/api/v1/usage/metrics/view"), 501, true);
    let wrong_view = usage_view_probe("POST", Some("/api/v1/admin/usage/metrics/view"), 501, true);
    let unmatched = usage_view_probe("GET", None, 501, true);
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("HEAD");
        reveal_strlit("/api/v1/usage/metrics/view");
        reveal_strlit("/api/v1/admin/usage/metrics/view");
        reveal_strlit("/api/v1/usage/metrics/initial/view");
        reveal_strlit("/api/v1/admin/usage/metrics/initial/view");
    }
    assert(public == (status == 501 && marked) && admin == (status == 501 && marked) && public_post && admin_get && !missing_mark && !wrong_status && !other_method && !wrong_view && !unmatched); // checks usage_view_probe_rule with request_activity_cases::check_usage_view_probe in request_activity::request_activity_excludes_only_exact_routes_and_typed_views
}

pub fn check_audit_target_prefix() {
    let agent = audit_target_prefix("agents", "{id}");
    let workspace = audit_target_prefix("workspaces", "{workspace_id}");
    let wrong_kind = audit_target_prefix("sandboxes", "{agent_id}");
    let wrong_collection = audit_target_prefix("archive", "{id}");
    proof {
        reveal_strlit("agents"); reveal_strlit("sandboxes"); reveal_strlit("workspaces"); reveal_strlit("archive");
        reveal_strlit("{id}"); reveal_strlit("{workspace_id}"); reveal_strlit("{agent_id}");
    }
    let ghost agent_exact = match agent {
        Some(prefix) => prefix@ == seq![b'a', b'g', b't', b'_'],
        None => false,
    };
    let ghost workspace_exact = match workspace {
        Some(prefix) => prefix@ == seq![b'w', b'k', b's', b'_'],
        None => false,
    };
    assert(agent_exact && workspace_exact && wrong_kind is None && wrong_collection is None); // checks audit_target_prefix_rule with request_activity_cases::check_audit_target_prefix in request_activity::request_activity_attributes_the_first_valid_resource
}

pub fn check_audit_target_value(value: &[u8], prefix: &[u8; 4])
    requires value.len() == 36,
             forall |i: int| 0 <= i < 4 ==> #[trigger] value@[i] == prefix@[i],
             forall |i: int| 4 <= i < value.len() ==> #[trigger] value@[i] == b'9',
{
    let exact = audit_target_value(value, prefix);
    let short = audit_target_value(&[], prefix);
    assert(exact && !short); // checks audit_target_value_rule with request_activity_cases::check_audit_target_value in request_activity::request_activity_attributes_the_first_valid_resource
}

pub fn check_first_audit_target(segments: &[(&str, &str)]) {
    let actual = first_audit_target(segments);
    let mixed_segments: &[(&str, &str)] = &[
        ("sandboxes", "unrelated"),
        ("{id}", "sbx_00000000000000000000000000000000"),
        ("agents", "unrelated"),
        ("{agent_id}", "agt_00000000000000000000000000000000"),
    ];
    let short_segments: &[(&str, &str)] = &[
        ("agents", "unrelated"),
        ("{agent_id}", "agt_000"),
    ];
    let mixed = first_audit_target(mixed_segments);
    let short = first_audit_target(short_segments);
    proof {
        reveal_strlit("sandboxes");
        reveal_strlit("agents");
        reveal_strlit("{id}");
        reveal_strlit("{agent_id}");
        reveal_strlit("sbx_00000000000000000000000000000000");
        reveal_strlit("agt_00000000000000000000000000000000");
        reveal_strlit("agt_000");
        assert(is_ascii("sbx_00000000000000000000000000000000"));
        assert(is_ascii("agt_00000000000000000000000000000000"));
        assert(is_ascii("agt_000"));
        is_ascii_spec_bytes("sbx_00000000000000000000000000000000");
        is_ascii_spec_bytes("agt_00000000000000000000000000000000");
        is_ascii_spec_bytes("agt_000");
        let first = "sbx_00000000000000000000000000000000".spec_bytes();
        assert(first.len() == 36 && first.subrange(0, 4) =~= seq![b's', b'b', b'x', b'_']);
        assert(forall |i: int| 4 <= i < 36 ==> #[trigger] first[i] == b'0');
        assert("agt_000".spec_bytes().len() == 7);
        assert(audit_target_candidate(mixed_segments@, 1));
        assert forall |i: int| !audit_target_candidate(short_segments@, i) by {
            if 1 <= i < short_segments.len() {
                assert(i == 1);
                assert(short_segments@[i].1.spec_bytes().len() == 7);
            }
        };
    }
    let ghost in_bounds = match actual {
        Some(index) => 0 < index < segments.len(),
        None => true,
    };
    assert(in_bounds && mixed == Some(1usize) && short is None); // checks audit_target_first_rule with request_activity_cases::check_first_audit_target in request_activity::request_activity_attributes_the_first_valid_resource
}

pub fn check_retained_activity_action(classified: RequestAction) {
    let ghost original = classified;
    let action = retained_activity_action(classified);
    let read = retained_activity_action(RequestAction::Read);
    let update = retained_activity_action(RequestAction::Update);
    let ghost correspondence = match action {
        cma_types::ActivityAction::Authenticate => original is Authenticate,
        cma_types::ActivityAction::Read => original is Read,
        cma_types::ActivityAction::Create => original is Create,
        cma_types::ActivityAction::Update => original is Update,
        cma_types::ActivityAction::Delete => original is Delete,
        _ => false,
    };
    assert(correspondence && read == cma_types::ActivityAction::Read && update == cma_types::ActivityAction::Update); // checks retained_activity_action_rule with request_activity_cases::check_retained_activity_action in request_activity::request_activity_classifies_the_exact_method_and_route
}

}
