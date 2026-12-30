use cma_gateway::request_activity::*;
use vstd::prelude::*;

verus! {

pub fn check_request_action(path: &str, path_bytes: &[u8]) {
    let auth_bytes: &[u8] = &[b'/', b'a', b'u', b't', b'h', b'/'];
    let other_bytes: &[u8] = &[];
    let auth = request_action("DELETE", "/auth/logout", auth_bytes, "/auth/logout");
    let session = request_action("POST", "/auth/session", auth_bytes, "/receipt");
    let receipt = request_action("POST", "/receipt", other_bytes, "/receipt");
    let update = request_action("PATCH", "/resource", other_bytes, "/receipt");
    let extension = request_action("OPTIONS", "/resource", other_bytes, "/receipt");
    let delete = request_action("DELETE", "/resource", other_bytes, "/receipt");
    let possible_delete = request_action("DELETE", path, path_bytes, "/receipt");
    proof {
        reveal_strlit("/auth/logout");
        reveal_strlit("/auth/session");
        reveal_strlit("/receipt");
        reveal_strlit("/resource");
        assert(auth_bytes@ =~= seq![b'/', b'a', b'u', b't', b'h', b'/']);
    }
    assert(auth is Authenticate && session is Create && receipt is Read && update is Update && extension is Read && delete is Delete && ((possible_delete is Authenticate) || (possible_delete is Delete))); // checks request_action_rule with request_activity_cases::check_request_action in request_activity::request_activity_classifies_the_exact_method_and_route
}

pub fn check_request_outcome(status: u16) {
    let actual = request_outcome(status);
    let switching = request_outcome(101);
    let redirect = request_outcome(399);
    let refused = request_outcome(400);
    let failed = request_outcome(500);
    assert(((actual is Refused) == (400 <= status < 500)) && ((actual is Succeeded) == (status == 101 || 200 <= status < 400)) && switching is Succeeded && redirect is Succeeded && refused is Refused && failed is Failed); // checks request_outcome_rule with request_activity_cases::check_request_outcome in request_activity::request_activity_preserves_the_exact_status_evidence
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

}
