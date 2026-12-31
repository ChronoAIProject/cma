use cma_runtime::mutation_receipt::FenceView;
use cma_runtime::conflict_lineage::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_history_window(loser: i64, current: i64, capacity: i64) {
    let result = history_window(loser,current,capacity);
    let edge = history_window(41,43,2);
    let over = history_window(41,44,2);
    let overflow = history_window(-1,i64::MAX,2);
    let empty = history_window(41,41,0);
    assert(empty is Empty && edge == Window::Read(2) && over is Refuse && overflow is Invalid && (result is Read ==> current > loser)); // checks history_window_rule with conflict_lineage_client::check_history_window in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_history_length(actual: i64, expected: i64) {
    let result = history_length(actual,expected);
    let complete = history_length(2,2);
    let partial = history_length(1,2);
    assert(complete && !partial && (result ==> actual == expected)); // checks history_length_rule with conflict_lineage_client::check_history_length in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_admission_at(first: i64, offset: i64, stored: i64) {
    let result = admission_at(first,offset,stored);
    let ok = admission_at(4,0,5);
    let gap = admission_at(4,1,7);
    let max = admission_at(i64::MAX,0,0);
    assert(ok == Some(true) && gap == Some(false) && max is None && (result == Some(true) ==> stored as int == first as int + offset + 1)); // checks admission_at_rule with conflict_lineage_client::check_admission_at in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_purge_identity(id: &str, operation: &str, slot: &str, expected: &str) {
    let result = purge_identity(id,operation,slot,expected);
    let ok = purge_identity("a","a","s","s");
    let other = purge_identity("a","a","s","x");
    proof { reveal_strlit("s"); reveal_strlit("x"); }
    assert(ok && !other && (result ==> id@ == operation@)); // checks purge_identity_rule with conflict_lineage_client::check_purge_identity in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_closing_barrier(value: i64, blocked: i64) {
    let result = closing_barrier(value,blocked);
    let first = closing_barrier(1,1);
    let zero = closing_barrier(0,1);
    let unblocked = closing_barrier(1,0);
    assert(first == Some(0i64) && zero is None && unblocked is None && (result is Some ==> blocked == 1 && result->Some_0 < value)); // checks closing_barrier_rule with conflict_lineage_client::check_closing_barrier in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_active_purge(operation: &str, requested: &str, rank: i64, actual: i64) {
    let result = active_purge(operation,requested,rank,actual);
    let ok = active_purge("p","p",4,4);
    let stale = active_purge("p","p",3,4);
    assert(ok && !stale && (result ==> operation@ == requested@)); // checks active_purge_rule with conflict_lineage_client::check_active_purge in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_purge_lineage(origin: u64, stored: u64, fenced: u64, rank: i64, actual: i64, purge: i64) {
    let result = purge_lineage(origin,stored,fenced,rank,actual,purge);
    let ok = purge_lineage(1,1,1,7,7,8);
    let tie = purge_lineage(1,1,1,7,7,7);
    assert(ok && !tie && (result ==> actual < purge && origin <= fenced)); // checks purge_lineage_rule with conflict_lineage_client::check_purge_lineage in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_permit_coordinates(workspace: &str, slot: &str, w: &str, s: &str) {
    let result = permit_coordinates(workspace,slot,w,s);
    let ok = permit_coordinates("w","s","w","s");
    let swapped = permit_coordinates("w","s","s","w");
    proof { reveal_strlit("w"); reveal_strlit("s"); }
    assert(ok && !swapped && (result ==> slot@ == s@)); // checks permit_coordinates_rule with conflict_lineage_client::check_permit_coordinates in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_removal_action(evidence: i64, current: Option<(i64,i64)>) {
    let result = removal_action(evidence,current);
    let absent = removal_action(1,None);
    let pending = removal_action(1,Some((2,1)));
    let later = removal_action(1,Some((3,1)));
    assert(absent is Retain && pending is QueryPending && later is Superseded && (result is QueryPending ==> current is Some && current->Some_0.0 > evidence)); // checks removal_action_rule with conflict_lineage_client::check_removal_action in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_later_evidence(row: Admission<'_>, barriers: (i64,i64), active: Option<&str>) {
    let result = later_evidence(row,barriers,active);
    let pending = Admission { operation: "op", action: "purge_agent_slot", sandbox_barrier: 0, workspace_barrier: 0, generation: b"\0\0\0\0\0\0\0\0", boot_id: None, state: 1, terminal_rank: None, outcome: None };
    let ok = later_evidence(pending,(0,0),Some("op"));
    let stale = later_evidence(pending,(1,0),Some("op"));
    let settled = later_evidence(Admission { state: 2, outcome: Some(b"{}"), terminal_rank: Some(1), ..pending },(0,0),Some("op"));
    proof {
        assert(pending.generation@ =~= b"\0\0\0\0\0\0\0\0"@);
    }
    assert(ok is Pending && stale is Reject && settled is Reject && (result is Pending ==> row.state == 1 && row.outcome is None)); // checks later_evidence_rule with conflict_lineage_client::check_later_evidence in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_retained_loser(action: &str, state: i64, sandbox: i64, workspace: i64, expected: (i64,i64)) {
    let result = retained_loser(action,state,sandbox,workspace,expected);
    let ok = retained_loser("open_agent_complete",3,1,2,(1,2));
    let success = retained_loser("open_agent_complete",2,1,2,(1,2));
    assert(ok && !success && (result ==> state != 2 && expected.1 == workspace)); // checks retained_loser_rule with conflict_lineage_client::check_retained_loser in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_cleanup_origin(store: &str, current_store: &str, generation: u64, current: u64, fenced: u64, origin: u64) {
    let result = cleanup_origin(store,current_store,generation,current,fenced,origin);
    let ok = cleanup_origin("s","s",1,1,1,1);
    let future = cleanup_origin("s","s",2,1,1,1);
    assert(ok && !future && (result ==> generation <= current && origin > 0)); // checks cleanup_origin_rule with conflict_lineage_client::check_cleanup_origin in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_boot_lineage(generation:&[u8], boot:Option<&str>, expected:u64) {
    let result = boot_lineage(generation,boot,expected);
    let malformed = boot_lineage(&[],Some("b"),1);
    let unbound = boot_lineage(&[],None,1);
    let accepted = boot_lineage(b"\0\0\0\0\0\0\0\0",None,1);
    assert(malformed is None && unbound == Some(false) && accepted == Some(true) && (result is None ==> boot is Some)); // checks boot_lineage_rule with conflict_lineage_client::check_boot_lineage in conflict_lineage::conflict_lineage_boundaries
}

pub fn check_matching_barriers(sandbox:i64, workspace:i64, expected:(i64,i64)) {
    let result = matching_barriers(sandbox,workspace,expected);
    let ok = matching_barriers(1,2,(1,2));
    let reversed = matching_barriers(1,2,(2,1));
    assert(ok && !reversed && (result ==> expected.0 == sandbox && expected.1 == workspace)); // checks matching_barriers_rule with conflict_lineage_client::check_matching_barriers in conflict_lineage::conflict_lineage_boundaries
}


pub fn check_refusal_matches(fence:FenceView<'_>, owner:(&str,&str,&str), admission:(&str,u64,i64,i64,i64), bounds:(u64,u64)) {
    let result = refusal_matches(fence,owner,admission,bounds);
    let claim = FenceView {
        store_id: "s", workspace_id: "w", slot_id: "a", generation: 1,
        operation: "o", originating_fence: 2, fenced_at: 3,
        sandbox_barrier: 4, workspace_barrier: 5, admission_rank: 6,
    };
    let scope = ("s", "w", "a");
    let exact = refusal_matches(claim,scope,("o",2,4,5,6),(1,3));
    let other = refusal_matches(claim,scope,("o",2,4,5,7),(1,3));
    assert(exact && !other && (result ==> fence.admission_rank == admission.4 && fence.fenced_at <= bounds.1)); // checks refusal_matches_rule with conflict_lineage_client::check_refusal_matches in conflict_lineage::conflict_lineage_boundaries
}

}
