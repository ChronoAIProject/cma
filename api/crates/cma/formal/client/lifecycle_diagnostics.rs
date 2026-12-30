//! Independent assertions over the production log decisions.
#![feature(proc_macro_hygiene)]

use vstd::prelude::*;

#[path = "../../src/sandbox/lifecycle_diagnostics/rules.rs"]
mod rules;

verus! {
fn check_age(now: i64, accepted: i64) {
    let age = rules::age_ms(now, accepted);
    assert(now > accepted ==> age as int + accepted as int == now as int);
    let future = rules::age_ms(10, 11);
    assert(future == 0);
    let recent = rules::age_ms(11, 10);
    assert(recent == 1);
    let oldest = rules::age_ms(i64::MAX, i64::MIN);
    assert(oldest == u64::MAX);
}

fn check_threshold(attempt: u32, age: u64) {
    let emit = rules::qualifies(attempt, age);
    assert(attempt > 4 ==> emit);
    assert(age < 900_001 && attempt < 5 ==> !emit);
    let fifth = rules::qualifies(5, 0);
    assert(fifth);
    let at_age_limit = rules::qualifies(4, 900_000);
    assert(!at_age_limit);
    let above_age_limit = rules::qualifies(1, 900_001);
    assert(above_age_limit);
}

fn check_interval(elapsed: u128) {
    let due = rules::claim_due(elapsed);
    assert(due ==> elapsed > 59_999);
    let early = rules::claim_due(59_999);
    assert(!early);
    let due = rules::claim_due(60_000);
    assert(due);
}

fn check_labels() {
    let phase = rules::agent_phase("sandbox_ready");
    assert(phase@ == "sandbox_ready"@);
    let phase = rules::agent_phase("workspace_runtime");
    assert(phase@ == "workspace_runtime"@);
    let foreign_phase = rules::agent_phase("foreign phase");
    assert(foreign_phase@ == "unrecorded"@);
    let step = rules::agent_step("ready");
    assert(step@ == "ready"@);
    let foreign_step = rules::agent_step("foreign status");
    assert(foreign_step@ == "unrecorded"@);
}

fn check_identity(bytes: &[u8]) {
    let valid = rules::is_agent_id(bytes);
    assert(valid ==> bytes@.len() == 32);
    let uppercase: [u8; 32] = [b'G'; 32];
    let bad = rules::is_agent_id(&uppercase);
    assert(uppercase@[0] == b'G');
    assert(!bad);
    let short = rules::is_agent_id(&[b'0'; 31]);
    assert(!short);
    let good = rules::is_agent_id(&[b'a'; 32]);
    assert(good);
}

fn check_sandbox_identity(bytes: &[u8]) {
    let valid = rules::is_sandbox_id(bytes);
    assert(valid ==> bytes@.len() == 36 && bytes@[0] == b's'
        && bytes@[1] == b'b' && bytes@[2] == b'x' && bytes@[3] == b'_');
    let mut id: [u8; 36] = [b'a'; 36];
    id[0] = b's';
    id[1] = b'b';
    id[2] = b'x';
    id[3] = b'_';
    assert(id@[0] == b's' && id@[1] == b'b' && id@[2] == b'x' && id@[3] == b'_');
    assert(forall|j: int| 4 <= j < 36 ==> #[trigger] id@[j] == b'a');
    let canonical = rules::is_sandbox_id(&id);
    assert(canonical);
    let mut bad = id;
    bad[0] = b'w';
    assert(bad@[0] == b'w');
    let other_resource = rules::is_sandbox_id(&bad);
    assert(!other_resource);
    bad[0] = b's';
    bad[35] = b'G';
    assert(bad@[35] == b'G');
    let bad_suffix = rules::is_sandbox_id(&bad);
    assert(!bad_suffix);
}

fn check_error_kind() {
    let typed = rules::previous_agent_error(true, true);
    assert(typed@ == "sandbox_limit_reached"@);
    let legacy = rules::previous_agent_error(false, true);
    assert(legacy@ == "unclassified"@);
    let empty = rules::previous_agent_error(false, false);
    assert(empty@ == "none"@);
}

fn check_lease_admission() {
    let normal = rules::lease_admission_ms(150, 30);
    assert(normal == 120);
    let underflow = rules::lease_admission_ms(i64::MIN, 1);
    assert(underflow == i64::MIN);
    let overflow = rules::lease_admission_ms(i64::MAX, -1);
    assert(overflow == i64::MAX);
}

fn check_attempt_number(retries: u32) {
    let attempt = rules::attempt_number(retries);
    assert(attempt > retries || attempt == u32::MAX);
    let zero = rules::attempt_number(0);
    assert(zero == 1);
    let fifth = rules::attempt_number(4);
    assert(fifth == 5);
    let max = rules::attempt_number(u32::MAX);
    assert(max == u32::MAX);
}

fn check_dispatch_end() {
    let success = rules::dispatch_end(rules::Dispatch::Published);
    assert(success is Some && success->Some_0 is Succeeded);
    let rollback = rules::dispatch_end(rules::Dispatch::RolledBack);
    assert(rollback is Some && rollback->Some_0 is RolledBack);
    let pending = rules::dispatch_end(rules::Dispatch::Pending);
    assert(pending is None);
}
}
