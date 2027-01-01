use cma_sandbox_adapter::hosted_access::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_runtime_scope() {
    let yes = runtime_scope(("s",1),("s",1));
    let drift = runtime_scope(("s",1),("s",2));
    let outside = runtime_scope(("s",1),("t",1));
    assert(yes && !drift && !outside); // checks runtime_scope_rule with hosted_access::check_runtime_scope in hosted_access_tests::runtime_scope_boundaries
}

pub fn check_readiness() {
    let yes = readiness(true,"a","a",true,false);
    let drift = readiness(true,"a","b",true,false);
    let outside = readiness(false,"a","a",true,false);
    assert(yes is Ready && drift is Stale && outside is Unsupported); // checks access_readiness_rule with hosted_access::check_readiness in hosted_access_tests::readiness_boundaries
}

pub fn check_read_budget() {
    let yes = read_budget(1,1);
    let drift = read_budget(0,1);
    let outside = read_budget(2,1);
    assert(yes && !drift && !outside); // checks file_budget_rule with hosted_access::check_read_budget in hosted_access_tests::read_budget_boundaries
}

pub fn check_file_target() {
    proof { reveal_strlit(""); reveal_strlit("/"); reveal_strlit("a"); }
    let yes = file_target("a");
    let drift = file_target("");
    let outside = file_target("/");
    assert(yes && !drift && outside); // checks file_target_rule with hosted_access::check_file_target in hosted_access_tests::file_target_boundaries
}

pub fn check_write_digest() {
    proof { reveal_strlit("a"); reveal_strlit(""); }
    proof {
        assert("a".spec_bytes().len() == 1) by (compute);
        assert("".spec_bytes().len() == 0) by (compute);
    }
    let yes = write_digest(None);
    let drift = write_digest(Some("a"));
    let outside = write_digest(Some(""));
    assert(yes && !drift && !outside); // checks file_compare_digest_rule with hosted_access::check_write_digest in hosted_access_tests::write_digest_boundaries
}

pub fn check_workspace_lineage() {
    let yes = workspace_lineage("repo","repo");
    let drift = workspace_lineage("repo","other");
    let outside = workspace_lineage("a","A");
    assert(yes && !drift && !outside); // checks workspace_lineage_rule with hosted_access::check_workspace_lineage in hosted_access_tests::workspace_lineage_boundaries
}

pub fn check_purge_slot() {
    let yes = purge_slot("slot","slot");
    let drift = purge_slot("first","last");
    let outside = purge_slot("one","ONE");
    assert(yes && !drift && !outside); // checks purge_slot_rule with hosted_access::check_purge_slot in hosted_access_tests::purge_slot_boundaries
}

pub fn check_stopped_slot() {
    let yes = stopped_slot("slot","slot",0);
    let drift = stopped_slot("slot","slot",1);
    let outside = stopped_slot("a","b",0);
    assert(yes && !drift && !outside); // checks stopped_slot_rule with hosted_access::check_stopped_slot in hosted_access_tests::stopped_slot_boundaries
}

pub fn check_restart_lineage() {
    let yes = restart_lineage(("s","a"),("s","a"));
    let drift = restart_lineage(("s","a"),("s","b"));
    let outside = restart_lineage(("s","a"),("t","a"));
    assert(yes && !drift && !outside); // checks restart_lineage_rule with hosted_access::check_restart_lineage in hosted_access_tests::restart_lineage_boundaries
}

pub fn check_context_recovery() {
    let yes = context_recovery(Some(1),false);
    let drift = context_recovery(Some(0),false);
    let outside = context_recovery(Some(1),true);
    assert(yes && !drift && !outside); // checks context_recovery_rule with hosted_access::check_context_recovery in hosted_access_tests::context_recovery_boundaries
}

pub fn check_attachment_scope() {
    let yes = attachment_scope("c",None,1);
    let drift = attachment_scope("c",Some("d"),1);
    let outside = attachment_scope("c",None,0);
    assert(yes && !drift && !outside); // checks attachment_scope_rule with hosted_access::check_attachment_scope in hosted_access_tests::attachment_scope_boundaries
}

pub fn check_attachment_receipt() {
    let yes = attachment_receipt("s",Some("s"));
    let drift = attachment_receipt("s",Some("t"));
    let outside = attachment_receipt("s",None);
    assert(yes && !drift && !outside); // checks attachment_receipt_rule with hosted_access::check_attachment_receipt in hosted_access_tests::attachment_receipt_boundaries
}

pub fn check_conversation_size() {
    let yes = conversation_size(512);
    let drift = conversation_size(513);
    let outside = conversation_size(0);
    assert(yes && !drift && !outside); // checks conversation_size_rule with hosted_access::check_conversation_size in hosted_access_tests::conversation_size_boundaries
}

pub fn check_retained_successor() {
    let yes = retained_successor("s","s",1,2,true,true,true);
    let drift = retained_successor("s","s",1,2,true,true,false);
    let outside = retained_successor("s","s",1,1,true,true,true);
    assert(yes && !drift && !outside); // checks retained_successor_rule with hosted_access::check_retained_successor in hosted_access_tests::retained_successor_boundaries
}

pub fn check_cache_attachment() {
    let absent = cache_attachment(None, false);
    let absent_adopted = cache_attachment(None, true);
    let retained = cache_attachment(Some((true, false)), false);
    let retained_adopted = cache_attachment(Some((true, true)), true);
    let allowed = cache_attachment(Some((false, true)), true);
    let ordinary = cache_attachment(Some((false, true)), false);
    let refused = cache_attachment(Some((false, false)), true);
    assert(absent is Insert && absent_adopted is Insert && retained is Keep && retained_adopted is Keep && allowed is Insert && ordinary is Refuse && refused is Refuse); // checks cache_attachment_rule with hosted_access::check_cache_attachment in hosted_access_tests::cache_attachment_boundaries
}

pub fn check_transition_identity() {
    proof { reveal_strlit(""); reveal_strlit("c"); reveal_strlit("h"); reveal_strlit("v"); }
    let yes = transition_identity("h","h",2,2,true,"c","v");
    let drift = transition_identity("h","h",2,2,false,"c","v");
    let outside = transition_identity("h","h",2,2,true,"","v");
    assert(yes && !drift && !outside); // checks transition_identity_rule with hosted_access::check_transition_identity in hosted_access_tests::transition_identity_boundaries
}

pub fn check_transition_successor() {
    let yes = transition_successor(1,2,true);
    let drift = transition_successor(2,2,true);
    let outside = transition_successor(1,2,false);
    assert(yes && !drift && !outside); // checks transition_successor_rule with hosted_access::check_transition_successor in hosted_access_tests::transition_successor_boundaries
}

pub fn check_finality_scope() {
    let yes = finality_scope(true,"op","op");
    let drift = finality_scope(false,"op","op");
    let outside = finality_scope(true,"op","old");
    assert(yes && !drift && !outside); // checks finality_scope_rule with hosted_access::check_finality_scope in hosted_access_tests::finality_scope_boundaries
}

pub fn check_retirement_home(home: Option<u64>) {
    let result = retirement_home(home);
    assert(result == match home { Some(original) => Ok(original), None => Err("retirement requires the original home") }); // checks retirement_home_rule with hosted_access::check_retirement_home in hosted_access_tests::retirement_home_requires_original_value
}

pub fn check_retirement_target() {
    let yes = retirement_target("a","a");
    let drift = retirement_target("a","b");
    let outside = retirement_target("b","a");
    assert(yes && !drift && !outside); // checks retirement_target_rule with hosted_access::check_retirement_target in hosted_access_tests::retirement_target_boundaries
}

pub fn check_suspend_evidence() {
    let yes = suspend_evidence("r","r","1","1",Some("a"),"a");
    let drift = suspend_evidence("r","r","1","1",None,"a");
    let outside = suspend_evidence("r","r","1","2",Some("a"),"a");
    assert(yes && !drift && !outside); // checks suspend_evidence_rule with hosted_access::check_suspend_evidence in hosted_access_tests::suspend_evidence_boundaries
}

pub fn check_retained_image() {
    let yes = retained_image(4,"img",4,Some("img"));
    let drift = retained_image(4,"img",4,None);
    let outside = retained_image(4,"img",5,Some("img"));
    assert(yes && !drift && !outside); // checks retained_image_rule with hosted_access::check_retained_image in hosted_access_tests::retained_image_boundaries
}

pub fn check_archive_echo() {
    let yes = archive_echo("a","a");
    let drift = archive_echo("a","b");
    let outside = archive_echo("b","a");
    assert(yes && !drift && !outside); // checks archive_echo_rule with hosted_access::check_archive_echo in hosted_access_tests::archive_echo_boundaries
}


pub fn compare_write_bytes(text:&str) {
    let accepted = write_digest(Some(text));
    assert(accepted ==> text.spec_bytes().len() == 64);
    assert(accepted ==> forall |i:int| 0 <= i < 64 ==> {
        let b=#[trigger] text.spec_bytes()[i];
        48 <= b <= 57 || 65 <= b <= 70 || 97 <= b <= 102
    });
}
}
