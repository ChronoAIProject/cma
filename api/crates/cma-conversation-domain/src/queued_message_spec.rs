verus! {

pub open spec fn queued_message_transition_rule(
    state: QueuedMessageState,
    action: QueuedMessageAction,
    plan: Option<QueuedMessageTransition>,
) -> bool {
    match action {
        QueuedMessageAction::FenceDispatch(at) => {
            &&& (plan is Some) == (state is Queued)
            &&& plan is Some ==> {
                let next = plan->Some_0;
                &&& next.state is DispatchFenced
                &&& next.fence is Replace
                &&& next.fence->Replace_0 is Some
                &&& next.fence->Replace_0->Some_0@ == at@
            }
        },
        QueuedMessageAction::Deliver => {
            &&& (plan is Some) == (state is DispatchFenced || state is RecoveryRequired)
            &&& plan is Some ==> plan->Some_0.state is Delivered && plan->Some_0.fence is Keep
        },
        QueuedMessageAction::RequireRecovery => {
            &&& (plan is Some) == (state is DispatchFenced)
            &&& plan is Some ==> plan->Some_0.state is RecoveryRequired && plan->Some_0.fence is Keep
        },
        QueuedMessageAction::RetryPreWrite => {
            &&& (plan is Some) == (state is DispatchFenced)
            &&& plan is Some ==> plan->Some_0.state is Queued && plan->Some_0.fence is Replace
                && plan->Some_0.fence->Replace_0 is None
        },
    }
}

} // verus!
