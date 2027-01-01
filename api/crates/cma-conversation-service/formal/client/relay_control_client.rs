use cma_conversation_service::relay_control::{
    admit_drain_request, exact_drain_custody, ready_membership, drain_path, drain_completion, drain_client_status,
    drain_scope,
};

verus! {

pub fn check_ready_membership(path: &str, ready: bool) {
    let actual = ready_membership(path, ready);
    proof { reveal_strlit("/ready"); reveal_strlit("/ready/"); }
    let sample0 = ready_membership("/ready",false);
    let sample1 = ready_membership("/ready",true);
    let sample2 = ready_membership("/ready/",false);
    assert(sample0 && !sample1 && !sample2 && (actual <==> (!ready && path@ == "/ready"@))); // checks ready_membership_rule with check_ready_membership in relay_control_boundaries
}

pub fn check_drain_path(path: &str) {
    let actual = drain_path(path);
    proof { reveal_strlit("/internal/agent-manager/v1/drain"); reveal_strlit("/internal/agent-manager/v1/drain/"); }
    let sample0 = drain_path("/internal/agent-manager/v1/drain");
    let sample1 = drain_path("/internal/agent-manager/v1/drain/");
    assert(sample0 && !sample1 && (actual <==> (path@ == "/internal/agent-manager/v1/drain"@))); // checks drain_path_rule with check_drain_path in relay_control_boundaries
}

pub fn check_admit_drain_request(method: &str, loopback: bool, count: usize) {
    let actual = admit_drain_request(method, loopback, count);
    proof { reveal_strlit("GET"); reveal_strlit("POST"); }
    let sample0 = admit_drain_request("POST",true,1);
    let sample1 = admit_drain_request("POST",true,0);
    let sample2 = admit_drain_request("POST",true,2);
    let sample3 = admit_drain_request("POST",false,1);
    let sample4 = admit_drain_request("GET",true,1);
    assert(sample0 && !sample1 && !sample2 && !sample3 && !sample4 && (actual <==> (loopback && count == 1 && method@ == "POST"@))); // checks admit_drain_request_rule with check_admit_drain_request in relay_control_boundaries
}

pub fn check_exact_drain_custody(sender: &str, agent: &str, instance: &str, epoch: u64, protocol: u32, current: u32) {
    let actual = exact_drain_custody(sender, agent, instance, epoch, protocol, current);
    proof { reveal_strlit("prestop"); reveal_strlit("manager-drain"); reveal_strlit("operator"); }
    let sample0 = exact_drain_custody("prestop","manager-drain","prestop",0,4,4);
    let sample1 = exact_drain_custody("prestop","manager-drain","prestop",1,4,4);
    let sample2 = exact_drain_custody("prestop","manager-drain","prestop",0,3,4);
    let sample3 = exact_drain_custody("operator","manager-drain","prestop",0,4,4);
    assert(sample0 && !sample1 && !sample2 && !sample3 && (actual <==> (epoch == 0 && protocol == current && sender@ == "prestop"@ && agent@ == "manager-drain"@ && instance@ == "prestop"@))); // checks exact_drain_custody_rule with check_exact_drain_custody in relay_control_boundaries
}

pub fn check_drain_client_status(status: u16) {
    let actual = drain_client_status(status);
    let sample0 = drain_client_status(204);
    let sample1 = drain_client_status(200);
    let sample2 = drain_client_status(202);
    let sample3 = drain_client_status(503);
    assert(sample0 && !sample1 && !sample2 && !sample3 && (actual <==> (status == 204))); // checks drain_client_status_rule with check_drain_client_status in relay_control_boundaries
}

pub fn check_drain_completion(completed: bool) {
    let actual = drain_completion(completed);
    let ready = drain_completion(true);
    let pending = drain_completion(false);
    assert(ready == 204 && pending == 503 && actual == (if completed { 204u16 } else { 503u16 })); // checks drain_completion_rule with check_drain_completion in relay_control_boundaries
}

pub fn check_drain_scope(admission: Option<u8>, fallback: u8) {
    let actual = drain_scope(admission, fallback);
    let scoped = drain_scope(Some(11u8), 9u8);
    let manager = drain_scope(None, 9u8);
    assert(scoped == 11 && manager == 9 && (admission is Some ==> actual == admission->Some_0)); // checks drain_scope_rule with check_drain_scope in relay_control_boundaries
}
}
