use cma_conversation_service::forward::{
    request_field, response_field, track_write, peer_refused, peer_error, read_recovery,
};

verus! {

pub fn check_request_field(name: &str) {
    let actual = request_field(name);
    proof { reveal_strlit("x-cma-file-owner-handoff"); reveal_strlit("x-cma-file-write-not-entered"); reveal_strlit("x-cma-file-preview-identity"); reveal_strlit("accept"); }
    let safe = request_field("accept");
    let private = request_field("x-cma-file-preview-identity");
    assert(safe && !private && (actual <==> !(name@ == "x-cma-file-owner-handoff"@ || name@ == "x-cma-file-write-not-entered"@ || name@ == "x-cma-file-preview-identity"@))); // checks request_field_rule with check_request_field in forward_boundaries
}

pub fn check_response_field(name: &str) {
    let actual = response_field(name);
    proof { reveal_strlit("connection"); reveal_strlit("transfer-encoding"); reveal_strlit("keep-alive"); reveal_strlit("upgrade"); reveal_strlit("proxy-authenticate"); reveal_strlit("proxy-authorization"); reveal_strlit("trailer"); reveal_strlit("x-cma-file-owner-handoff"); reveal_strlit("x-cma-file-write-not-entered"); reveal_strlit("accept"); }
    let safe = response_field("accept");
    let private = response_field("x-cma-file-write-not-entered");
    assert(safe && !private && (actual <==> !(name@ == "connection"@ || name@ == "transfer-encoding"@ || name@ == "keep-alive"@ || name@ == "upgrade"@ || name@ == "proxy-authenticate"@ || name@ == "proxy-authorization"@ || name@ == "trailer"@ || name@ == "x-cma-file-owner-handoff"@ || name@ == "x-cma-file-write-not-entered"@))); // checks response_field_rule with check_response_field in forward_boundaries
}

pub fn check_track_write(settings: bool, enabled: bool, eligible: bool) {
    let actual = track_write(settings, enabled, eligible);
    let case0 = track_write(true, false, false);
    let case1 = track_write(false, true, true);
    let case2 = track_write(false, false, true);
    let case3 = track_write(false, true, false);
    assert(case0 && case1 && !case2 && !case3 && (actual <==> (settings || enabled) && (settings || eligible))); // checks track_write_rule with check_track_write in forward_boundaries
}

pub fn check_peer_refused(status: u16, verified: bool) {
    let actual = peer_refused(status, verified);
    let case0 = peer_refused(503, true);
    let case1 = peer_refused(503, false);
    let case2 = peer_refused(502, true);
    assert(case0 && !case1 && !case2 && (actual <==> verified && status == 503)); // checks peer_refused_rule with check_peer_refused in forward_boundaries
}

pub fn check_peer_error(status: u16) {
    let actual = peer_error(status);
    let case0 = peer_error(399);
    let case1 = peer_error(400);
    let case2 = peer_error(599);
    let case3 = peer_error(600);
    assert(!case0 && case1 && case2 && !case3 && (actual <==> 400 <= status < 600)); // checks peer_error_rule with check_peer_error in forward_boundaries
}

pub fn check_read_recovery(connect_failure: bool, status: Option<u16>, reported: bool) {
    let actual = read_recovery(connect_failure, status, reported);
    let case0 = read_recovery(true, None, false);
    let case1 = read_recovery(false, None, true);
    let case2 = read_recovery(false, Some(503), true);
    let case3 = read_recovery(false, Some(503), false);
    let case4 = read_recovery(false, Some(502), true);
    assert(case0 && !case1 && case2 && !case3 && !case4 && (actual <==> (status is None && connect_failure) || (status is Some && status->Some_0 == 503 && reported))); // checks read_recovery_rule with check_read_recovery in forward_boundaries
}
}
