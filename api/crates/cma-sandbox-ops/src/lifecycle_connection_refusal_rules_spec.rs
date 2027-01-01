verus! {

pub open spec fn lifecycle_connection_refusal_rule(
    error: LifecycleConnectionFailure, result: LifecycleConnectionRefusal,
) -> bool {
    match error {
        LifecycleConnectionFailure::ConnectionsRequired(services) =>
            match result {
                LifecycleConnectionRefusal::Services(actual) => actual@ == services@,
                _ => false,
            },
        LifecycleConnectionFailure::SetupRequired =>
            match result {
                LifecycleConnectionRefusal::Setup(name) => name@ == "cma-credentials"@,
                _ => false,
            },
        LifecycleConnectionFailure::Unavailable(_) => result is Unavailable,
    }
}

}
