use cma_runtime::admission::JournalStatus;
use cma_runtime::indexed_process::*;
use cma_runtime::mutation_subject::MutationSubject;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_held_generation(current:u64, scope:u64) {
    let result = held_generation(current,scope);
    let ok = held_generation(9,0);
    let no = held_generation(9,10);
    assert(ok == Some(9u64) && no is None && (scope > current ==> result is None)); // checks held_generation_rule with indexed_process_client::check_held_generation in indexed_process::indexed_process_boundaries
}

pub fn check_held_key(actual:HeldKey<'_>, expected:HeldKey<'_>) {
    let result = held_key(actual,expected);
    let same = held_key(HeldKey::Resource("k"),HeldKey::Resource("k"));
    let other = held_key(HeldKey::Generation(3),HeldKey::Generation(4));
    let mismatch = held_key(HeldKey::Resource("3"),HeldKey::Generation(3));
    assert(same && !other && !mismatch && (result && actual is Generation ==> expected is Generation)); // checks held_key_rule with indexed_process_client::check_held_key in indexed_process::indexed_process_boundaries
}

pub fn check_authority_anchor(p:Option<u64>, a:Option<u64>, z:Option<u64>) {
    let result = authority_anchor(p,a,z);
    let ok = authority_anchor(None,Some(4),Some(8));
    let no = authority_anchor(None,None,None);
    assert(ok == Some((1usize,8u64)) && no is None && (p is Some ==> result is Some && result->Some_0.0 == 0)); // checks authority_anchor_rule with indexed_process_client::check_authority_anchor in indexed_process::indexed_process_boundaries
}

pub fn check_stored_columns(actual:[Option<&[u8]>;3], source:[Option<&[u8]>;3]) {
    let result = stored_columns(actual,source);
    let ok = stored_columns([None,None,None],[None,None,None]);
    let no = stored_columns([None,None,None],[None,None,Some(b"x")]);
    assert(ok && !no && (result && actual@[2] is None ==> source@[2] is None)); // checks stored_columns_rule with indexed_process_client::check_stored_columns in indexed_process::indexed_process_boundaries
}

pub fn check_retire_pending(status:JournalStatus) {
    let result = retire_pending(status);
    let ok = retire_pending(JournalStatus::Indeterminate);
    let no = retire_pending(JournalStatus::Started);
    assert(ok && !no && (result ==> !(status is Started))); // checks retire_pending_rule with indexed_process_client::check_retire_pending in indexed_process::indexed_process_boundaries
}

pub fn check_affected_process(subject:MutationSubject<'_>, status:JournalStatus) {
    let result = affected_process(subject,status);
    let ok = affected_process(MutationSubject::CloseAgent { agent:"a" },JournalStatus::Completed);
    let no = affected_process(MutationSubject::CloseAgent { agent:"a" },JournalStatus::Failed);
    assert(ok is Some && ok->Some_0@ == "a"@ && no is None && (result is Some ==> subject is OpenAgent || status is Completed)); // checks affected_process_rule with indexed_process_client::check_affected_process in indexed_process::indexed_process_boundaries
}

pub fn check_opening_owner(subject:MutationSubject<'_>, requested:&str) {
    let result = opening_owner(subject,requested);
    let ok = opening_owner(MutationSubject::OpenAgent { agent:"a",cwd:"c",home:"h" },"a");
    let no = opening_owner(MutationSubject::OpenAgent { agent:"a",cwd:"c",home:"h" },"b");
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); reveal_strlit("h"); }
    assert(ok && !no && (result ==> subject is OpenAgent)); // checks opening_owner_rule with indexed_process_client::check_opening_owner in indexed_process::indexed_process_boundaries
}

pub fn check_refresh_process(rows:usize) {
    let result = refresh_process(rows);
    let ok = refresh_process(0);
    let no = refresh_process(1);
    assert(ok && !no && (result ==> rows == 0)); // checks refresh_process_rule with indexed_process_client::check_refresh_process in indexed_process::indexed_process_boundaries
}

pub fn check_process_counter(change:i64) {
    let result = process_counter(change);
    let ok = process_counter(3);
    let no = process_counter(-1);
    assert(ok == CounterAction::Credit(3) && no is Debit && (result is Debit ==> change < 0)); // checks process_counter_rule with indexed_process_client::check_process_counter in indexed_process::indexed_process_boundaries
}

pub fn check_integrity_reply(reply:&str) {
    let result = integrity_reply(reply);
    let ok = integrity_reply("ok");
    let no = integrity_reply("OK");
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); reveal_strlit("h"); }
    proof { reveal_strlit("ok"); reveal_strlit("OK"); assert("ok"@ =~= seq!['o','k']); }
    assert(ok && !no && (result ==> reply@.len() == 2)); // checks integrity_reply_rule with indexed_process_client::check_integrity_reply in indexed_process::indexed_process_boundaries
}

pub fn check_process_count(count:u64) {
    let result = process_count(count);
    let ok = process_count(9223372036854775807);
    let no = process_count(9223372036854775808);
    assert(ok == Some(i64::MAX) && no is None && (result is Some ==> result->Some_0 >= 0)); // checks process_count_rule with indexed_process_client::check_process_count in indexed_process::indexed_process_boundaries
}

pub fn check_retained_open(status:JournalStatus, closed:bool, operation:&str, projected:Option<&str>) {
    let result = retained_open(status,closed,operation,projected);
    let ok = retained_open(JournalStatus::Completed,false,"a",Some("a"));
    let no = retained_open(JournalStatus::Completed,false,"a",None);
    assert(ok == Some(true) && no is None && (result == Some(true) ==> projected is Some)); // checks retained_open_rule with indexed_process_client::check_retained_open in indexed_process::indexed_process_boundaries
}

pub fn check_process_coordinates(actual:Option<(&str,&str)>, projected:Option<(&str,&str)>) {
    let result = process_coordinates(actual,projected);
    let ok = process_coordinates(Some(("c","h")),Some(("c","h")));
    let no = process_coordinates(Some(("c","h")),Some(("h","c")));
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); reveal_strlit("h"); }
    assert(ok && !no && (result && actual is Some ==> actual->Some_0.0@ == projected->Some_0.0@)); // checks process_coordinates_rule with indexed_process_client::check_process_coordinates in indexed_process::indexed_process_boundaries
}

pub fn check_sealed_generation(admission:&str, stored:&[u8], expected:u64) {
    let result = sealed_generation(admission,stored,expected);
    let ok = sealed_generation("import_held",&[0,0,0,0,0,0,0,2],2);
    let no = sealed_generation("import_held",&[],2);
    assert(ok && !no && (result ==> admission@ == "import_held"@ && expected > 0)); // checks sealed_generation_rule with indexed_process_client::check_sealed_generation in indexed_process::indexed_process_boundaries
}

}
