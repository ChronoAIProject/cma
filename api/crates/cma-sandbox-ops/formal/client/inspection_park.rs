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

pub fn check_inspection_start_route_rule(
    returned: InspectionOwner<'_>,
    admitted: InspectionOwner<'_>,
    runtime: &str,
    expected: Option<&str>,
    kind: cma_sandbox_domain::lease::MajorOpKind,
    failure: InspectionRefusalClass,
) {
    let ghost actual = (returned.agent@, returned.member@, returned.epoch, returned.protocol);
    let ghost needed = (admitted.agent@, admitted.member@, admitted.epoch, admitted.protocol);
    let ghost same = actual == needed && expected.is_some() && expected->Some_0@ == runtime@;
    let ghost start_allowed = !(kind is StartAgent) || failure is Other;
    let observed = inspection_start_route(returned, admitted, runtime, expected, kind, failure);
    assert(observed <==> same && start_allowed); // checks inspection_start_route_rule with check_inspection_start_route_rule in inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
    let withheld = inspection_start_route(
        InspectionOwner { agent: "a", member: "m", epoch: 2, protocol: 4 },
        InspectionOwner { agent: "a", member: "m", epoch: 2, protocol: 4 },
        "runtime", Some("runtime"),
        cma_sandbox_domain::lease::MajorOpKind::StartAgent,
        InspectionRefusalClass::Deadline,
    );
    assert(!withheld);
    let allowed = inspection_start_route(
        InspectionOwner { agent: "a", member: "m", epoch: 2, protocol: 4 },
        InspectionOwner { agent: "a", member: "m", epoch: 2, protocol: 4 },
        "runtime", Some("runtime"),
        cma_sandbox_domain::lease::MajorOpKind::RestartAgent,
        InspectionRefusalClass::Deadline,
    );
    assert(allowed);
}

}
