use cma_runtime::conflict_capture::*;
use cma_runtime::mutation_receipt::FenceView;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_capture_scope(scope: Scope<'_>, workspace:&str, slot:&str) {
    let result = capture_scope(scope,workspace,slot);
    let ok = capture_scope(Scope::Slot("a","s"),"a","s");
    let no = capture_scope(Scope::Slot("a","s"),"a","t");
    proof { reveal_strlit("s"); }
    proof { reveal_strlit("t"); }
    proof { reveal_strlit("x"); }
    proof { reveal_strlit("a"); }
    proof { reveal_strlit("b"); }
    assert(ok is Slot && no is Refuse && (result is Slot ==> scope is Slot)); // checks capture_scope_rule with conflict_capture_client::check_capture_scope in conflict_capture::conflict_capture_boundaries
}

pub fn check_evidence_writable(state:i64) {
    let result = evidence_writable(state);
    let ok = evidence_writable(1);
    let no = evidence_writable(4);
    assert(ok && !no && (result ==> state == 1)); // checks evidence_writable_rule with conflict_capture_client::check_evidence_writable in conflict_capture::conflict_capture_boundaries
}

pub fn check_refusal_permit(action:&str, operation:&str, expected:&str) {
    let result = refusal_permit(action,operation,expected);
    let ok = refusal_permit("open_agent_complete","a","a");
    let no = refusal_permit("open_agent_complete","a","b");
    proof { reveal_strlit("s"); }
    proof { reveal_strlit("t"); }
    proof { reveal_strlit("x"); }
    proof { reveal_strlit("a"); }
    proof { reveal_strlit("b"); }
    assert(ok && !no && (result ==> operation@ == expected@)); // checks refusal_permit_rule with conflict_capture_client::check_refusal_permit in conflict_capture::conflict_capture_boundaries
}

pub fn check_opening_receipt(action:&str, state:i64) {
    let result = opening_receipt(action,state);
    let ok = opening_receipt("open_agent_complete",3);
    let no = opening_receipt("open_agent_complete",2);
    assert(ok && !no && (result ==> state == 1 || state == 3)); // checks opening_receipt_rule with conflict_capture_client::check_opening_receipt in conflict_capture::conflict_capture_boundaries
}

pub fn check_observation_fence(child:u64, origin:u64) {
    let result = observation_fence(child,origin);
    let ok = observation_fence(5,4);
    let no = observation_fence(3,4);
    assert(ok == 5 && no == 4 && result >= origin && result >= child); // checks observation_fence_rule with conflict_capture_client::check_observation_fence in conflict_capture::conflict_capture_boundaries
}

pub fn check_observed_workspace(row:Option<(i64,i64)>) {
    let result = observed_workspace(row);
    let ok = observed_workspace(Some((2,1)));
    let no = observed_workspace(Some((2,0)));
    assert(ok == 1 && no == 2 && (row is None ==> result == 0)); // checks observed_workspace_rule with conflict_capture_client::check_observed_workspace in conflict_capture::conflict_capture_boundaries
}

pub fn check_evidence_store(a:&str, b:&str) {
    let result = evidence_store(a,b);
    let ok = evidence_store("s","s");
    let no = evidence_store("s","x");
    proof { reveal_strlit("s"); }
    proof { reveal_strlit("t"); }
    proof { reveal_strlit("x"); }
    proof { reveal_strlit("a"); }
    proof { reveal_strlit("b"); }
    assert(ok && !no && (result ==> a@ == b@)); // checks evidence_store_rule with conflict_capture_client::check_evidence_store in conflict_capture::conflict_capture_boundaries
}

pub fn check_sandbox_advanced(old:i64, new:i64) {
    let result = sandbox_advanced(old,new);
    let ok = sandbox_advanced(1,2);
    let no = sandbox_advanced(2,2);
    assert(ok && !no && (result ==> old < new)); // checks sandbox_advanced_rule with conflict_capture_client::check_sandbox_advanced in conflict_capture::conflict_capture_boundaries
}

pub fn check_last_admission(rank:i64, current:i64) {
    let result = last_admission(rank,current);
    let ok = last_admission(3,3);
    let no = last_admission(2,3);
    assert(ok && !no && (result ==> current == rank)); // checks last_admission_rule with conflict_capture_client::check_last_admission in conflict_capture::conflict_capture_boundaries
}

pub fn check_completion_witness(rows:&[i64], count:i64) {
    let result = completion_witness(rows,count);
    let ranks = &[4,7,2];
    let ok = completion_witness(ranks,7);
    let extra = &[4,8,7];
    let no = completion_witness(extra,7);
    proof {
        assert forall|i:int| 0 <= i < 3 implies (#[trigger] ranks@[i]) <= 7 by { assert(i == 0 || i == 1 || i == 2); }
        assert(ranks@[1] == 7);
        assert(extra@[1] > 7);
    }
    assert(ok && !no && (result ==> rows@.len() > 0)); // checks completion_witness_rule with conflict_capture_client::check_completion_witness in conflict_capture::conflict_capture_boundaries
}

pub fn check_workspace_lineage(a:(u64,u64,i64,i64,Option<i64>), b:(u64,i64,i64,i64), limit:FenceLimit) {
    let result = workspace_lineage(a,b,limit);
    let ok = workspace_lineage((3,5,1,2,Some(4)),(3,1,2,4),FenceLimit::AgentSlot(5));
    let no = workspace_lineage((3,5,1,2,Some(6)),(3,1,2,4),FenceLimit::AgentSlot(5));
    assert(ok && !no && (result ==> a.4 == Some(b.3) && a.0 == b.0)); // checks workspace_lineage_rule with conflict_capture_client::check_workspace_lineage in conflict_capture::conflict_capture_boundaries
}

pub fn check_purge_ceiling(fenced:u64, limit:FenceLimit) {
    let result = purge_ceiling(fenced,limit);
    let ok = purge_ceiling(5,FenceLimit::AgentSlot(5));
    let no = purge_ceiling(5,FenceLimit::Workspace(5));
    assert(ok && !no && (result ==> limit is AgentSlot)); // checks purge_ceiling_rule with conflict_capture_client::check_purge_ceiling in conflict_capture::conflict_capture_boundaries
}

pub fn check_refusal_limits(value:FenceView<'_>) {
    let sample = FenceView { store_id: "d", generation: 1, workspace_id: "w", slot_id: "s", operation: "a", fenced_at: 2, originating_fence: 2, sandbox_barrier: 0, workspace_barrier: 0, admission_rank: 1 };
    let result = refusal_limits(value);
    let ok = refusal_limits(sample);
    let no = refusal_limits(FenceView { admission_rank: 0, ..sample });
    assert(ok && !no && (result ==> value.admission_rank > 0 && value.originating_fence <= value.fenced_at)); // checks refusal_limits_rule with conflict_capture_client::check_refusal_limits in conflict_capture::conflict_capture_boundaries
}

pub fn check_coordinate_lengths(workspace:&[u8], slot:&[u8]) {
    let result = coordinate_lengths(workspace,slot);
    let ok = coordinate_lengths(b"w",b"s");
    let no = coordinate_lengths(b"w",b"");
    assert(ok && !no && (result ==> 0 < workspace@.len() <= 256 && 0 < slot@.len() <= 256)); // checks coordinate_lengths_rule with conflict_capture_client::check_coordinate_lengths in conflict_capture::conflict_capture_boundaries
}

pub fn check_operation_digest(bytes:&[u8]) {
    let result = operation_digest(bytes);
    let valid = &[97u8;64];
    let ok = operation_digest(valid);
    let bad = &[65u8;64];
    let no = operation_digest(bad);
    proof {
        assert forall|i:int| 0 <= i < 64 implies cma_runtime::enforcement::lower_hex_digit(#[trigger] valid@[i]) by {
            assert(valid@[i] == 97);
        }
        assert(bad@[63] == 65);
    }
    assert(ok && !no && (result ==> bytes@.len() == 64)); // checks operation_digest_rule with conflict_capture_client::check_operation_digest in conflict_capture::conflict_capture_boundaries
}

}
