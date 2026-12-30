use cma_sandbox_ops::worker::retry_rules::*;

verus! {
pub fn check_initial_native_home_rule(facts: InitialNativeHome) {
    let ghost generation = facts.credential_generation;
    let ghost runtime = facts.runtime;
    let ghost recovery = facts.home_recovery;
    let result = initial_native_home(facts);
    assert(result ==> generation == 0 && !runtime && !recovery); // checks initial_native_home_rule with check_initial_native_home_rule in retry_worker::initial_native_home_rule
    let mut facts = InitialNativeHome {
        provisioning_execution: true, runtime: false, suspended: false, retirement: false,
        interruption: false, home_recovery: false, unpublished_recovery: false, runtime_update: false,
        runtime_high_water: 1, credential_generation: 0, credential_delivered: false,
        credential_pending: false, credential_current: false, retained_native_claim: true, native_vct: true,
    };
    let accepted = initial_native_home(facts);
    assert(accepted);
    facts.credential_generation = 1;
    let refused = initial_native_home(facts);
    assert(!refused);
}
pub fn check_initial_native_class_rule(enabled: bool, attempt: u32, eligible: bool, machine: bool) {
    let result = initial_native_class(enabled, attempt, eligible, machine);
    assert(result.is_some() ==> enabled && attempt < 5 && eligible);
    let accepted = initial_native_class(true, 4, true, true);
    assert(accepted.is_some() && accepted.unwrap()@ == "machine"@);
    let refused = initial_native_class(true, 5, true, true);
    assert(refused.is_none()); // checks initial_native_class_rule with check_initial_native_class_rule in retry_worker::initial_native_class_rule
}
pub fn check_initial_home_recheck_rule(enabled: bool, retry: bool, absent: bool, assigned: bool) {
    let result = initial_home_recheck(enabled, retry, absent, assigned);
    assert(result ==> enabled && retry && absent && assigned);
    let accepted = initial_home_recheck(true, true, true, true);
    assert(accepted);
    let refused = initial_home_recheck(true, true, false, true);
    assert(!refused); // checks initial_home_recheck_rule with check_initial_home_recheck_rule in retry_worker::initial_home_recheck_rule
}
}
