verus! {

pub open spec fn trigger_publish_result<E>(capabilities: &[Capability], forbidden: E, result: Result<(), E>) -> bool {
    let allowed = capabilities@.contains(Capability::PublishTriggers);
    (result == Ok(())) == allowed && (result == Err(forbidden)) == !allowed
}

pub open spec fn trigger_launch_result<E>(capabilities: &[Capability], forbidden: E, result: Result<(), E>) -> bool {
    let allowed = capabilities@.contains(Capability::LaunchTriggers)
        || capabilities@.contains(Capability::CreateSandbox);
    (result == Ok(())) == allowed && (result == Err(forbidden)) == !allowed
}

}
