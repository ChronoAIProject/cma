verus! {

pub open spec fn selected_trigger_launch_result<T, E>(
    launch: Option<T>, input: bool, binding: bool, conflict: E, result: Result<Option<T>, E>,
) -> bool {
    let orphaned = launch is None && (input || binding);
    &&& (result == Err(conflict)) == orphaned
    &&& (result == Ok(launch)) == !orphaned
}
}
