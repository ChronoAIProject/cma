verus! {

pub open spec fn effective_workload_rule(
    requested: RuntimeWorkloadClass,
    scoped: Option<RuntimeWorkloadClass>,
    result: RuntimeWorkloadClass,
) -> bool {
    &&& requested != RuntimeWorkloadClass::Ordinary ==> result == requested
    &&& scoped.is_none() ==> result == requested
    &&& requested == RuntimeWorkloadClass::Ordinary && scoped.is_some()
        ==> Some(result) == scoped
}

pub open spec fn native_http_capacity_rule(
    class: RuntimeWorkloadClass,
    failure: RuntimeCapacityFailure,
) -> bool {
    &&& failure.kind == RuntimeCapacityKind::Request
    &&& failure.class == class
    &&& failure.reason == RuntimeCapacityReason::NativeHttpSessions
}

}
