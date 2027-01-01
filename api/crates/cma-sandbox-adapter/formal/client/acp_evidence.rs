use cma_sandbox_adapter::acp_evidence::*;
use vstd::prelude::*;

verus! {

pub fn observe_completion_envelope() {
    let yes = completion_envelope(true,1,"s","s","c","c","x","x",9_007_199_254_740_991);
    let drift = completion_envelope(true,1,"s","s","c","c","x","x",9_007_199_254_740_992);
    let limit = completion_envelope(true,1,"s","s","d","c","x","x",4);
    assert(yes && !drift && !limit); // checks completion_envelope_rule with acp_evidence::observe_completion_envelope in acp_evidence_tests::completion_envelope_edges
}

pub fn observe_completion_owner() {
    let yes = completion_owner(("s","b","n","o",7),("s","b","n","o",7));
    let drift = completion_owner(("s","b","n","o",7),("s","b","n","o",8));
    let limit = completion_owner(("s","b","n","o",7),("s","b","n","p",7));
    assert(yes && !drift && !limit); // checks completion_owner_rule with acp_evidence::observe_completion_owner in acp_evidence_tests::completion_owner_edges
}

pub fn observe_current_scope() {
    let yes = current_scope(1,"a","a",32);
    let drift = current_scope(1,"b","a",32);
    let limit = current_scope(1,"a","a",33);
    assert(yes && !drift && !limit); // checks current_scope_rule with acp_evidence::observe_current_scope in acp_evidence_tests::current_scope_edges
}

pub fn observe_current_width() {
    let yes = current_width(256,67);
    let drift = current_width(0,67);
    let limit = current_width(256,66);
    assert(yes && !drift && !limit); // checks current_width_rule with acp_evidence::observe_current_width in acp_evidence_tests::current_width_edges
}

pub fn observe_digest_depth() {
    let yes = digest_depth(64,false);
    let drift = digest_depth(65,false);
    let limit = digest_depth(64,true);
    assert(yes && !drift && !limit); // checks digest_depth_rule with acp_evidence::observe_digest_depth in acp_evidence_tests::digest_depth_edges
}

pub fn observe_digest_room() {
    let yes = digest_room(65535,1);
    let drift = digest_room(65535,2);
    let limit = digest_room(usize::MAX,1);
    assert(yes && !drift && !limit); // checks digest_room_rule with acp_evidence::observe_digest_room in acp_evidence_tests::digest_room_edges
}

pub fn observe_output_continuity() {
    let yes = output_continuity(17,17,Some(40),41);
    let drift = output_continuity(17,17,Some(u64::MAX),1);
    let limit = output_continuity(17,18,None,41);
    assert(yes && !drift && !limit); // checks output_continuity_rule with acp_evidence::observe_output_continuity in acp_evidence_tests::output_continuity_edges
}

pub fn observe_acknowledged_cursor() {
    let yes = acknowledged_cursor(4,5);
    let drift = acknowledged_cursor(5,5);
    let limit = acknowledged_cursor(5,4);
    assert(yes && !drift && !limit); // checks acknowledged_cursor_rule with acp_evidence::observe_acknowledged_cursor in acp_evidence_tests::acknowledged_cursor_edges
}

pub fn observe_output_startup() {
    let yes = output_startup(63,1,64);
    let drift = output_startup(63,2,64);
    let limit = output_startup(usize::MAX,1,64);
    assert(yes && !drift && !limit); // checks output_startup_rule with acp_evidence::observe_output_startup in acp_evidence_tests::output_startup_edges
}

pub fn observe_active_prompt() {
    let yes = active_prompt(Some("a"),"a");
    let drift = active_prompt(Some("b"),"a");
    let limit = active_prompt(None,"a");
    assert(yes && !drift && !limit); // checks active_prompt_rule with acp_evidence::observe_active_prompt in acp_evidence_tests::active_prompt_edges
}

pub fn observe_permission_transport() {
    let yes = permission_transport(1,false);
    let drift = permission_transport(1,true);
    let limit = permission_transport(0,false);
    assert(yes && !drift && !limit); // checks permission_transport_rule with acp_evidence::observe_permission_transport in acp_evidence_tests::permission_transport_edges
}

pub fn observe_retained_restore() {
    let yes = retained_restore(Some(-32601));
    let drift = retained_restore(Some(-32603));
    let limit = retained_restore(None);
    assert(yes && !drift && !limit); // checks retained_restore_rule with acp_evidence::observe_retained_restore in acp_evidence_tests::retained_restore_edges
}

pub fn observe_session_reply() {
    let yes = session_reply("a",None);
    let drift = session_reply("a",Some(None));
    let limit = session_reply("a",Some(Some("b")));
    assert(yes && !drift && !limit); // checks session_reply_rule with acp_evidence::observe_session_reply in acp_evidence_tests::session_reply_edges
}

pub fn observe_turn_scope() {
    let yes = turn_scope(false,true);
    let drift = turn_scope(false,false);
    let limit = turn_scope(true,false);
    assert(yes && !drift && limit); // checks turn_scope_rule with acp_evidence::observe_turn_scope in acp_evidence_tests::turn_scope_edges
}

pub fn observe_route_session() {
    let yes = route_session("a","a");
    let drift = route_session("a","b");
    let limit = route_session("b","a");
    assert(yes && !drift && !limit); // checks route_session_rule with acp_evidence::observe_route_session in acp_evidence_tests::route_session_edges
}

pub fn observe_permission_reply() {
    let yes = permission_reply(true,false);
    let drift = permission_reply(false,false);
    let limit = permission_reply(true,true);
    assert(yes && !drift && !limit); // checks permission_reply_rule with acp_evidence::observe_permission_reply in acp_evidence_tests::permission_reply_edges
}

pub fn observe_prompt_restore() {
    let yes = prompt_restore("x",Some("x"),true,Some("a"),"a");
    let drift = prompt_restore("x",Some("y"),true,Some("a"),"a");
    let limit = prompt_restore("x",Some("x"),false,Some("a"),"a");
    assert(yes && !drift && !limit); // checks prompt_restore_rule with acp_evidence::observe_prompt_restore in acp_evidence_tests::prompt_restore_edges
}

pub fn observe_resume_admission() {
    let yes = resume_admission(true,true);
    let drift = resume_admission(true,false);
    let limit = resume_admission(false,false);
    assert(yes && !drift && limit); // checks resume_admission_rule with acp_evidence::observe_resume_admission in acp_evidence_tests::resume_admission_edges
}

pub fn observe_subscription_output() {
    let yes = subscription_output(true,true);
    let drift = subscription_output(true,false);
    let limit = subscription_output(false,false);
    assert(yes && !drift && limit); // checks subscription_output_rule with acp_evidence::observe_subscription_output in acp_evidence_tests::subscription_output_edges
}

pub fn observe_budget_class() {
    let yes = budget_class(true,false);
    let drift = budget_class(false,false);
    let limit = budget_class(false,true);
    assert(yes && !drift && limit); // checks budget_class_rule with acp_evidence::observe_budget_class in acp_evidence_tests::budget_class_edges
}

pub fn observe_output_capability(version: u32, stream: u128) {
    let valid = output_capability(version, stream);
    assert(valid == (version == 1 && stream != 0)); // checks output_capability_rule with acp_evidence::observe_output_capability in acp_evidence_tests::output_capability_edges
}
}
