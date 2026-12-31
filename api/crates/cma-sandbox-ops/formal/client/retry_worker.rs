use cma_sandbox_ops::worker::retry_rules::*;
use cma_operation_runner::fenced_timeout::PhaseBError as ColdCreateFailure;

verus! {
pub fn check_relative_create_retry_rule(failure: &ColdCreateFailure<u32, u32>) {
    let accepted = relative_create_retry(failure);
    let delayed = relative_create_retry(&ColdCreateFailure::<u32, u32>::RetryAfter(50));
    let fatal = relative_create_retry(&ColdCreateFailure::<u32, u32>::Fatal);
    assert(delayed && !fatal && (accepted <==> (*failure) is RetryAfter)); // checks relative_create_retry_rule with check_relative_create_retry_rule in retry_worker::only_relative_create_retries_can_schedule_a_native_wake
}
pub fn check_cold_home_unpublished_rule(confirmed: Option<bool>) {
    let accepted = cold_home_unpublished(confirmed);
    let unpublished = cold_home_unpublished(Some(false));
    let published = cold_home_unpublished(Some(true));
    let missing = cold_home_unpublished(None);
    assert(unpublished && !published && !missing && (accepted <==> confirmed == Some(false))); // checks cold_home_unpublished_rule with check_cold_home_unpublished_rule in retry_worker::cold_home_wake_requires_a_qualified_unpublished_home
}
pub fn check_cold_home_wake_rule(readiness: ColdHomeReadiness, class: Option<&str>, delay_nanos: u128) {
    let wake = cold_home_wake(readiness, class, delay_nanos);
    let start = cold_home_wake(ColdHomeReadiness::Other, Some("plain"), 2_000_000_000);
    let bounded = cold_home_wake(ColdHomeReadiness::Pending, Some("plain"), 2_000_000_000);
    let ghost exact = match (readiness, class) {
        (ColdHomeReadiness::Pending, Some(label)) => wake matches ColdHomeWake::FromObservation { class: actual, delay_nanos: scaled }
            && actual@ == label@ && scaled as int
                == if delay_nanos > 1_000_000_000 { 1_000_000_000int } else { delay_nanos as int },
        _ => wake is FromStart,
    };
    let ghost bounded_exact = bounded matches ColdHomeWake::FromObservation { class: label, delay_nanos: cap }
        && label@ == "plain"@ && cap == 1_000_000_000;
    assert(exact && start is FromStart && bounded_exact); // checks cold_home_wake_rule with check_cold_home_wake_rule in retry_worker::cold_home_wake_retains_the_configured_base_and_pending_class
}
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
