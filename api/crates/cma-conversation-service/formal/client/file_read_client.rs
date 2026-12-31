use cma_conversation_service::file_read::{
    can_consider_handoff, confirms_handoff, destination_changed, file_read_marker, read_route, reported_handoff, read_scope,

};

verus! {

pub fn check_file_read_marker() {
    let marker = file_read_marker();
    assert(marker.0@ == "x-cma-file-owner-handoff"@); // checks file_read_marker_rule with check_file_read_marker in file_read_boundaries
    assert(marker.1@ == "1"@);
}

pub fn check_read_route(method: &str, operation: Option<&str>) {
    let actual = read_route(method, operation);
    proof { reveal_strlit("HEAD"); reveal_strlit("GET"); reveal_strlit("POST"); }
    let get = read_route("GET", Some("files/tree"));
    let head = read_route("HEAD", Some("files/download"));
    let post = read_route("POST", Some("files/tree"));
    let missing = read_route("GET", None);
    assert(get && head && !post && !missing && (actual ==> method@ == "GET"@ || method@ == "HEAD"@)); // checks read_route_rule with check_read_route in file_read_boundaries
}

pub fn check_destination_changed(reason: &str, authority: Option<&str>) {
    let actual = destination_changed(reason, authority);
    proof {
        reveal_strlit("owner_missing"); reveal_strlit("owner_member_unavailable");
        reveal_strlit("authority_changed"); reveal_strlit("owner_lookup_unavailable");
        reveal_strlit("local_acquire_error"); reveal_strlit("lease_deadline");
        reveal_strlit("local_authority_unavailable"); reveal_strlit("resolved_authority_current");
        reveal_strlit("resolved_owner_token");
    }
    let absent = destination_changed("owner_missing", None);
    let lease = destination_changed("authority_changed", Some("lease_deadline"));
    let uncertain = destination_changed("owner_lookup_unavailable", None);
    let failed = destination_changed("authority_changed", Some("local_acquire_error"));
    assert(absent && lease && !uncertain && !failed && (actual ==> reason@ == "owner_missing"@ || reason@ == "owner_member_unavailable"@ || reason@ == "authority_changed"@)); // checks destination_changed_rule with check_destination_changed in file_read_boundaries
}

pub fn check_can_consider_handoff(read: bool, bytes: Option<u64>, proofs: usize) {
    let actual = can_consider_handoff(read, bytes, proofs);
    let empty = can_consider_handoff(true, Some(0), 1);
    let unknown = can_consider_handoff(true, None, 1);
    let duplicate = can_consider_handoff(true, Some(0), 2);
    assert(empty && !unknown && !duplicate && (actual <==> read && bytes == Some(0u64) && proofs == 1)); // checks can_consider_handoff_rule with check_can_consider_handoff in file_read_boundaries
}

pub fn check_confirms_handoff(reports: bool, agent: &str, owner: &str, instance: &str, receiver: &str, protocol: u32, current: u32) {
    let actual = confirms_handoff(reports, agent, owner, instance, receiver, protocol, current);
    let match_owner = confirms_handoff(true, "a", "a", "p", "p", 4, 4);
    let version = confirms_handoff(true, "a", "a", "p", "p", 3, 4);
    let old = confirms_handoff(false, "a", "a", "p", "p", 4, 4);
    assert(match_owner && !version && !old && (actual <==> reports && agent@ == owner@ && instance@ == receiver@ && protocol == current)); // checks confirms_handoff_rule with check_confirms_handoff in file_read_boundaries
}

pub fn check_reported_handoff(first: Option<&str>, number: usize) {
    let actual = reported_handoff(first, number);
    let first_only = reported_handoff(Some("1"), 1);
    let duplicate = reported_handoff(Some("1"), 2);
    let absent = reported_handoff(None, 0);
    assert(first_only && !duplicate && !absent && (actual <==> first is Some && first->Some_0@ == "1"@ && number == 1)); // checks reported_handoff_rule with check_reported_handoff in file_read_boundaries
}

pub fn check_read_scope(retry: bool) {
    let actual = read_scope(retry);
    let peer = read_scope(true);
    let ordinary = read_scope(false);
    assert(peer && !ordinary && (actual <==> retry)); // checks read_scope_rule with check_read_scope in file_read_boundaries
}
}
