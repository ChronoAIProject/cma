verus! {

pub open spec fn lifecycle_callback_rule(
    observed: LifecycleCallbackRead<'_>, result: LifecycleCallback<'_>,
) -> bool {
    match (observed, result) {
        (LifecycleCallbackRead::Unknown, LifecycleCallback::Unknown) => true,
        (LifecycleCallbackRead::Missing, LifecycleCallback::Clear) => true,
        (LifecycleCallbackRead::Observed { status, .. }, LifecycleCallback::Clear) =>
            status is Deleted,
        (LifecycleCallbackRead::Observed { status, agent_id }, LifecycleCallback::Format(output)) =>
            !(status is Deleted) && output@ == agent_id@,
        _ => false,
    }
}

}
