use cma_sandbox_ops::agent_worker::inspection_park_rules::*;

verus! {

pub fn check_inspection_refusal_rule(refused: InspectionOwner<'_>, admitted: InspectionOwner<'_>, runtime: &str, bound: Option<&str>) {
    let ghost observed_epoch = refused.epoch;
    let ghost admitted_epoch = admitted.epoch;
    let valid = matches_inspection_refusal(refused, admitted, runtime, bound);
    assert(valid ==> observed_epoch == admitted_epoch && bound.is_some() && bound.unwrap()@ == runtime@); // checks inspection_refusal_rule with check_inspection_refusal_rule in inspection_park::inspection_parking_binds_the_exact_owner_and_runtime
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
    assert(allowed ==> !(starting && transient)); // checks inspection_start_exception_rule with check_inspection_start_exception_rule in inspection_park::inspection_parking_binds_the_exact_owner_and_runtime
    let deferred = permits_start_inspection_park(true, true);
    assert(!deferred);
    let ordinary = permits_start_inspection_park(false, true);
    assert(ordinary);
}

}
