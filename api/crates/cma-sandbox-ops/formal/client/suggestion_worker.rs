use cma_sandbox_domain::{profiles::sandbox::ModelAccess, status::SandboxStatus};
use cma_sandbox_ops::suggestion_worker_rules::*;

verus! {
pub fn check_suggestion_owner_scope_rule(agent: &str, work: &str, sandbox: &str) {
    let actual = suggestion_owner_scope(agent, work, sandbox);
    let same = suggestion_owner_scope("own", "own", "own");
    let foreign = suggestion_owner_scope("own", "own", "other");
    proof { reveal_strlit("own"); reveal_strlit("other"); }
    assert(actual == (agent@ == work@ && agent@ == sandbox@) && same && !foreign); // checks suggestion_owner_scope_rule with suggestion_worker::check_suggestion_owner_scope_rule in suggestion_worker::suggestion_owner_scope_rule
}

pub fn check_suggestion_value_matches_rule(observed: &str, expected: &str) {
    let actual = suggestion_value_matches(observed, expected);
    let same = suggestion_value_matches("unchanged", "unchanged");
    let replaced = suggestion_value_matches("key-one", "key-two");
    proof { reveal_strlit("key-one"); reveal_strlit("key-two"); }
    assert(actual == (observed@ == expected@) && same && !replaced); // checks suggestion_value_matches_rule with suggestion_worker::check_suggestion_value_matches_rule in suggestion_worker::suggestion_value_matches_rule
}

pub fn check_suggestion_runtime_authorized_rule(status: SandboxStatus, model: ModelAccess, in_flight: bool, runtime: Option<u64>, agent: Option<u64>) {
    let actual = suggestion_runtime_authorized(status, model, in_flight, runtime, agent);
    let current = suggestion_runtime_authorized(SandboxStatus::Active, ModelAccess::ChronoaiManaged, false, Some(7), Some(7));
    let changed = suggestion_runtime_authorized(SandboxStatus::Active, ModelAccess::ChronoaiManaged, false, Some(7), Some(8));
    let ghost expected = status is Active && model is ChronoaiManaged && !in_flight && runtime.is_some() && runtime == agent;
    assert(actual == expected && current && !changed); // checks suggestion_runtime_authorized_rule with suggestion_worker::check_suggestion_runtime_authorized_rule in suggestion_worker::suggestion_runtime_authorized_rule
}

pub fn check_suggestion_expiry_permits_rule(expiry: Option<u64>, now: u64, window: u64) {
    let actual = suggestion_expiry_permits(expiry, now, window);
    let enough = suggestion_expiry_permits(Some(161), 100, 60);
    let boundary = suggestion_expiry_permits(Some(160), 100, 60);
    let absent = suggestion_expiry_permits(None, 100, 60);
    let ghost expected = expiry matches Some(seconds) && seconds as int > now as int + window as int;
    assert(actual == expected && enough && !boundary && !absent); // checks suggestion_expiry_permits_rule with suggestion_worker::check_suggestion_expiry_permits_rule in suggestion_worker::suggestion_expiry_permits_rule
}

pub fn check_suggestion_running_rule(observed: Option<u8>, running: u8) {
    let actual = suggestion_running(observed, running);
    let accepted = suggestion_running(Some(1), 1);
    let expired = suggestion_running(Some(5), 1);
    let absent = suggestion_running(None, 1);
    assert(actual == (observed == Some(running)) && accepted && !expired && !absent); // checks suggestion_running_rule with suggestion_worker::check_suggestion_running_rule in suggestion_worker::suggestion_running_rule
}

pub fn check_suggestion_slot_available_rule(in_flight: usize) {
    let actual = suggestion_slot_available(in_flight);
    let last = suggestion_slot_available(1);
    let full = suggestion_slot_available(2);
    assert(actual == (in_flight < 2) && last && !full); // checks suggestion_slot_available_rule with suggestion_worker::check_suggestion_slot_available_rule in suggestion_worker::suggestion_slot_available_rule
}

pub fn check_suggestion_tick_succeeded_rule(result: &Option<Result<u32, u32>>) {
    let actual = suggestion_tick_succeeded(result);
    let ok = suggestion_tick_succeeded(&Some(Ok::<u32, u32>(3)));
    let failed = suggestion_tick_succeeded(&Some(Err::<u32, u32>(4)));
    let absent = suggestion_tick_succeeded(&None::<Result<u32, u32>>);
    let ghost exact = match result { Some(Ok(_)) => actual, _ => !actual };
    assert(exact && ok && !failed && !absent); // checks suggestion_tick_succeeded_rule with suggestion_worker::check_suggestion_tick_succeeded_rule in suggestion_worker::suggestion_tick_succeeded_rule
}

pub fn check_suggestion_credential_authorized_rule(valid: bool, delivered: bool, scope_floor: u64, current: Option<u64>) {
    let actual = suggestion_credential_authorized(valid, delivered, scope_floor, current);
    let usable = suggestion_credential_authorized(true, true, 5, Some(6));
    let replaced = suggestion_credential_authorized(true, true, 5, Some(5));
    let undelivered = suggestion_credential_authorized(true, false, 0, Some(6));
    let no_floor = suggestion_credential_authorized(true, true, 0, None);
    let absent = suggestion_credential_authorized(true, true, 1, None);
    let ghost admitted_generation = match current { Some(generation) => generation > scope_floor, None => false };
    let ghost expected = valid && delivered && (scope_floor == 0 || admitted_generation);
    assert(actual == expected && usable && !replaced && !undelivered && no_floor && !absent); // checks suggestion_credential_authorized_rule with suggestion_worker::check_suggestion_credential_authorized_rule in suggestion_worker::suggestion_credential_authorized_rule
}
}
