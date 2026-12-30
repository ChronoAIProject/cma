use cma_sandbox_ops::agent_worker::acquisition_rules::*;

verus! {

pub fn check_acquisition_delay_rule(sampled: bool, control: bool, previous: Option<u64>) {
    let seconds = acquisition_delay_seconds(sampled, control, previous);
    assert((!sampled ==> seconds == 0) && (sampled && control ==> 2 <= seconds <= 4) && (sampled && control && previous == Some(4) ==> seconds == 4)); // checks acquisition_delay_rule with check_acquisition_delay_rule in acquisition_backoff::caps_delay_and_evicts_the_oldest_observation
    let repeated = acquisition_delay_seconds(true, true, Some(4));
    assert(repeated == 4);
    let initial = acquisition_delay_seconds(false, false, Some(30));
    assert(initial == 0);
}

pub fn check_acquisition_wait_rule(same_work: bool, before_retry: bool) {
    let waiting = acquisition_waiting(same_work, before_retry);
    assert(waiting ==> same_work && before_retry); // checks acquisition_wait_rule with check_acquisition_wait_rule in acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    let agree = acquisition_waiting(true, true);
    assert(agree);
    let displaced = acquisition_waiting(false, true);
    assert(!displaced);
}

pub fn check_acquisition_capacity_rule(entries: usize) {
    let full = acquisition_cache_full(entries);
    assert(full ==> entries >= 1024); // checks acquisition_capacity_rule with check_acquisition_capacity_rule in acquisition_backoff::caps_delay_and_evicts_the_oldest_observation
    let limit = acquisition_cache_full(1024);
    assert(limit);
    let spare = acquisition_cache_full(1023);
    assert(!spare);
}

pub fn check_acquisition_tracking_rule(present: bool, before_forget: bool) {
    let tracking = acquisition_tracking(present, before_forget);
    assert(tracking ==> present && before_forget); // checks acquisition_tracking_rule with check_acquisition_tracking_rule in acquisition_backoff::seed_only_delays_a_second_observation_of_the_same_work
    let tracked = acquisition_tracking(true, true);
    assert(tracked);
    let expired = acquisition_tracking(true, false);
    assert(!expired);
}

}

use cma_sandbox_ops::agent_worker::inspection_park_rules::*;

verus! {

pub fn check_inspection_refusal_rule(refused: InspectionOwner<'_>, admitted: InspectionOwner<'_>, runtime: &str, bound: Option<&str>) {
    let ghost observed_epoch = refused.epoch;
    let ghost admitted_epoch = admitted.epoch;
    let valid = matches_inspection_refusal(refused, admitted, runtime, bound);
    assert(valid ==> observed_epoch == admitted_epoch && bound.is_some() && bound.unwrap()@ == runtime@); // checks inspection_refusal_rule with check_inspection_refusal_rule in acquisition_backoff::inspection_parking_binds_the_exact_owner_and_runtime
    let exact = matches_inspection_refusal(
        InspectionOwner { agent: "agent", member: "worker", epoch: 3, protocol: 2 },
        InspectionOwner { agent: "agent", member: "worker", epoch: 3, protocol: 2 },
        "runtime", Some("runtime"),
    );
    assert(exact);
    let stale = matches_inspection_refusal(
        InspectionOwner { agent: "agent", member: "worker", epoch: 2, protocol: 2 },
        InspectionOwner { agent: "agent", member: "worker", epoch: 3, protocol: 2 },
        "runtime", Some("runtime"),
    );
    assert(!stale);
}

pub fn check_inspection_start_exception_rule(starting: bool, transient: bool) {
    let allowed = permits_start_inspection_park(starting, transient);
    assert(allowed ==> !(starting && transient)); // checks inspection_start_exception_rule with check_inspection_start_exception_rule in acquisition_backoff::inspection_parking_binds_the_exact_owner_and_runtime
    let deferred = permits_start_inspection_park(true, true);
    assert(!deferred);
    let ordinary = permits_start_inspection_park(false, true);
    assert(ordinary);
}

}
