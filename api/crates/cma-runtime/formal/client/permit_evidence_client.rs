use cma_runtime::permit_evidence::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_scope_equal(saved: (u8, &str, &str), requested: (u8, &str, &str)) {
    let result = scope_equal(saved, requested);
    let ok = scope_equal((3, "w", "s"), (3, "w", "s"));
    let no = scope_equal((3, "w", "s"), (3, "v", "s"));
    assert(ok && !no && (result ==> saved.1@ == requested.1@ && saved.2@ == requested.2@)); // checks scope_equal_rule with permit_evidence_client::check_scope_equal in permit_evidence::permit_evidence_boundaries
}

pub fn check_permit_open(action: &str, saved: &str, requested: &str, origin: u64, requested_origin: u64, held: (u8, &str, &str), target: (u8, &str, &str)) {
    proof { reveal_strlit("open_agent_complete"); reveal_strlit("remove_workspace"); reveal_strlit("remove_agent"); }
    let result = permit_open(action, saved, requested, origin, requested_origin, held, target);
    let ok = permit_open("open_agent_complete", "o", "o", 7, 7, (3,"w","a"), (3,"w","a"));
    let no = permit_open("open_agent_complete", "o", "o", 7, 7, (3,"w","a"), (3,"w","b"));
    assert(ok && !no && (result ==> origin == requested_origin && held.2@ == target.2@)); // checks permit_open_rule with permit_evidence_client::check_permit_open in permit_evidence::permit_evidence_boundaries
}

pub fn check_removal_barrier(workspace: Option<&str>, requested: &str, action: &str, descendants: i64, home: bool, parents: [i64; 2]) {
    proof { reveal_strlit("open_agent_complete"); reveal_strlit("remove_workspace"); reveal_strlit("remove_agent"); }
    let result = removal_barrier(workspace, requested, action, descendants, home, parents);
    let ok = removal_barrier(Some("w"), "w", "remove_workspace", 1, true, [17, 33]);
    let no = removal_barrier(Some("w"), "w", "remove_workspace", 1, false, [17, 33]);
    assert(ok == Some(17i64) && no == None && (result is Some ==> result->Some_0 == parents@[0])); // checks removal_barrier_rule with permit_evidence_client::check_removal_barrier in permit_evidence::permit_evidence_boundaries
}

pub fn check_permit_generation(held: [u8; 8], current: [u8; 8]) {
    let result = permit_generation(held, current);
    let ok = permit_generation(held, held);
    let a = [1u8; 8];
    let b = [0u8; 8];
    assert(a@[0] == 1 && b@[0] == 0);
    let no = permit_generation(a, b);
    assert(ok && !no && (result ==> held@[7] == current@[7])); // checks permit_generation_rule with permit_evidence_client::check_permit_generation in permit_evidence::permit_evidence_boundaries
}

pub fn check_permit_current(current: u64, accepted: u64) {
    let result = permit_current(current, accepted);
    let ok = permit_current(8, 8);
    let no = permit_current(8, 9);
    assert(ok && !no && (result ==> current == accepted)); // checks permit_current_rule with permit_evidence_client::check_permit_current in permit_evidence::permit_evidence_boundaries
}

pub fn check_permit_store(observed: &[u8], held: &[u8]) {
    let result = permit_store(observed, held);
    let ok = permit_store(b"x", b"x");
    let no = permit_store(b"x", b"xy");
    assert(ok && !no && (result ==> observed@.len() == held@.len())); // checks permit_store_rule with permit_evidence_client::check_permit_store in permit_evidence::permit_evidence_boundaries
}

pub fn check_permit_parents(observed: [i64; 2], held: [i64; 2]) {
    let result = permit_parents(observed, held);
    let ok = permit_parents([1,2], [1,2]);
    let no = permit_parents([1,2], [1,3]);
    assert(ok && !no && (result ==> observed@[1] == held@[1])); // checks permit_parents_rule with permit_evidence_client::check_permit_parents in permit_evidence::permit_evidence_boundaries
}

pub fn check_trash_history(action: &str) {
    proof { reveal_strlit("open_agent_complete"); reveal_strlit("remove_workspace"); reveal_strlit("remove_agent"); }
    let result = trash_history(action);
    let ok = trash_history("remove_workspace");
    let no = trash_history("remove_agent");
    assert(ok && !no && (result ==> action@ == "remove_workspace"@)); // checks trash_history_rule with permit_evidence_client::check_trash_history in permit_evidence::permit_evidence_boundaries
}

pub fn check_process_generation(home_bound: bool, generation: u64) {
    let result = process_generation(home_bound, generation);
    let ok = process_generation(true, 7);
    let no = process_generation(false, 7);
    assert(ok == 7u64 && no == 0u64 && (!home_bound ==> result == 0)); // checks process_generation_rule with permit_evidence_client::check_process_generation in permit_evidence::permit_evidence_boundaries
}

pub fn check_process_filter(length: usize) {
    let result = process_filter(length);
    let ok = process_filter(65536);
    let no = process_filter(65537);
    assert(ok && !no && (result ==> length <= 65536)); // checks process_filter_rule with permit_evidence_client::check_process_filter in permit_evidence::permit_evidence_boundaries
}

pub fn check_prepared_fence(fence: u64) {
    let result = prepared_fence(fence);
    let ok = prepared_fence(1);
    let no = prepared_fence(0);
    assert(ok && !no && (result ==> fence > 0)); // checks prepared_fence_rule with permit_evidence_client::check_prepared_fence in permit_evidence::permit_evidence_boundaries
}

pub fn check_prepared_state(state: i64, saved: Option<&str>, boot: &str) {
    let result = prepared_state(state, saved, boot);
    let ok = prepared_state(2, Some("b"), "b");
    let no = prepared_state(2, None, "b");
    assert(ok && !no && (result ==> saved is Some && state == 2)); // checks prepared_state_rule with permit_evidence_client::check_prepared_state in permit_evidence::permit_evidence_boundaries
}

pub fn check_prepared_latest(newest: Option<&str>, open: &str) {
    let result = prepared_latest(newest, open);
    let ok = prepared_latest(Some("o"), "o");
    let no = prepared_latest(Some("a"), "o");
    assert(ok && !no && (result ==> newest is Some)); // checks prepared_latest_rule with permit_evidence_client::check_prepared_latest in permit_evidence::permit_evidence_boundaries
}

pub fn check_prepared_epoch(state: i64, saved: Option<&str>, boot: &str, recorded: [i64; 2], live: [i64; 2], receipt: &[u8], expected: &[u8], newest: Option<&str>, open: &str) {
    let result = prepared_epoch(state, saved, boot, recorded, live, receipt, expected, newest, open);
    let ok = prepared_epoch(2, Some("b"), "b", [1,2], [1,2], receipt, receipt, Some("o"), "o");
    let no = prepared_epoch(2, Some("b"), "b", [1,2], [1,2], b"", b"g", Some("o"), "o");
    assert(ok && !no && (result ==> receipt@.len() == expected@.len() && recorded@[0] == live@[0] && saved is Some && newest is Some)); // checks prepared_epoch_rule with permit_evidence_client::check_prepared_epoch in permit_evidence::permit_evidence_boundaries
}
}
