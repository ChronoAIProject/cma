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
    assert(future == 0); // checks elapsed_rule with check_age in emits_on_fifth_attempt_and_strictly_after_fifteen_minutes
    let recent = rules::age_ms(11, 10);
    assert(recent == 1);
    let oldest = rules::age_ms(i64::MAX, i64::MIN);
    assert(oldest == u64::MAX);
}

fn check_threshold(attempt: u32, age: u64) {
    let emit = rules::qualifies(attempt, age);
    let fifth = rules::qualifies(5, 0);
    let at_age_limit = rules::qualifies(4, 900_000);
    let above_age_limit = rules::qualifies(1, 900_001);
    assert(((attempt > 4 ==> emit) && (age < 900_001 && attempt < 5 ==> !emit) && (fifth)) && (!at_age_limit) && (above_age_limit)); // checks qualifies_rule with check_threshold in emits_on_fifth_attempt_and_strictly_after_fifteen_minutes
}

fn check_interval(elapsed: u128) {
    let due = rules::claim_due(elapsed);
    let early = rules::claim_due(59_999);
    let at_interval = rules::claim_due(60_000);
    assert((due ==> elapsed > 59_999) && (!early) && (at_interval)); // checks claim_due_rule with check_interval in claims_are_rate_limited_per_operation_and_terminal_lines_are_independent
}

fn check_labels() {
    let phase = rules::agent_phase("sandbox_ready");
    assert(phase@ == "sandbox_ready"@); // checks agent_phase_rule with check_labels in agent_logs_the_recorded_sandbox_id_and_omits_malformed_ids
    let phase = rules::agent_phase("workspace_runtime");
    assert(phase@ == "workspace_runtime"@);
    let foreign_phase = rules::agent_phase("foreign phase");
    assert(foreign_phase@ == "unrecorded"@);
    let step = rules::agent_step("ready");
    assert(step@ == "ready"@); // checks agent_step_rule with check_labels in agent_logs_the_recorded_sandbox_id_and_omits_malformed_ids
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
    assert(good); // checks agent_id_rule with check_identity in agent_logs_the_recorded_sandbox_id_and_omits_malformed_ids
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
    assert(canonical); // checks sandbox_id_rule with check_sandbox_identity in agent_logs_the_recorded_sandbox_id_and_omits_malformed_ids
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
    assert(typed@ == "sandbox_limit_reached"@); // checks previous_error_rule with check_error_kind in agent_logs_the_recorded_sandbox_id_and_omits_malformed_ids
    let legacy = rules::previous_agent_error(false, true);
    assert(legacy@ == "unclassified"@);
    let empty = rules::previous_agent_error(false, false);
    assert(empty@ == "none"@);
}

fn check_lease_admission() {
    let normal = rules::lease_admission_ms(150, 30);
    let underflow = rules::lease_admission_ms(i64::MIN, 1);
    let overflow = rules::lease_admission_ms(i64::MAX, -1);
    assert((normal == 120) && (underflow == i64::MIN) && (overflow == i64::MAX)); // checks lease_admission_rule with check_lease_admission in claims_are_rate_limited_per_operation_and_terminal_lines_are_independent
}

fn check_attempt_number(retries: u32) {
    let attempt = rules::attempt_number(retries);
    let zero = rules::attempt_number(0);
    let fifth = rules::attempt_number(4);
    let max = rules::attempt_number(u32::MAX);
    assert((attempt as int == (if retries == u32::MAX { retries as int } else { retries as int + 1 }) && zero == 1) && (fifth == 5) && (max == u32::MAX)); // checks attempt_number_rule with check_attempt_number in emits_on_fifth_attempt_and_strictly_after_fifteen_minutes
}

fn check_dispatch_end() {
    let success = rules::dispatch_end(rules::Dispatch::Published);
    assert(success is Some && success->Some_0 is Succeeded); // checks dispatch_end_rule with check_dispatch_end in sandbox_dispatch_logs_only_terminal_results
    let rollback = rules::dispatch_end(rules::Dispatch::RolledBack);
    assert(rollback is Some && rollback->Some_0 is RolledBack);
    let pending = rules::dispatch_end(rules::Dispatch::Pending);
    assert(pending is None);
}
}
