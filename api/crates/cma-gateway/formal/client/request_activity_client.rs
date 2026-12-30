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
