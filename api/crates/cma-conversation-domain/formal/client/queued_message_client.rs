use cma_conversation_domain::queued_message::{
    queued_message_transition, QueuedMessageAction, QueuedMessageFence, QueuedMessageState,
};

verus! {

pub fn check_queued_message_transition(state: QueuedMessageState, fence_time: String) {
    let ghost expected_time = fence_time@;
    let dispatch = queued_message_transition(state, QueuedMessageAction::FenceDispatch(fence_time));
    let improper_dispatch = queued_message_transition(QueuedMessageState::Delivered, QueuedMessageAction::FenceDispatch("time".to_owned()));
    let delivered = queued_message_transition(QueuedMessageState::RecoveryRequired, QueuedMessageAction::Deliver);
    let recovery = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RequireRecovery);
    let retry = queued_message_transition(QueuedMessageState::DispatchFenced, QueuedMessageAction::RetryPreWrite);
    let refused = queued_message_transition(QueuedMessageState::Queued, QueuedMessageAction::Deliver);
    let ghost exact_dispatch = match dispatch {
        Some(plan) => match plan.fence {
            QueuedMessageFence::Replace(Some(time)) => state is Queued && plan.state is DispatchFenced && time@ == expected_time,
            _ => false,
        },
        None => !(state is Queued),
    };
    let ghost literals = improper_dispatch is None && refused is None
        && delivered is Some && delivered->Some_0.state is Delivered && delivered->Some_0.fence is Keep
        && recovery is Some && recovery->Some_0.state is RecoveryRequired && recovery->Some_0.fence is Keep
        && retry is Some && retry->Some_0.state is Queued && retry->Some_0.fence is Replace
        && retry->Some_0.fence->Replace_0 is None;
    assert(exact_dispatch && literals); // checks queued_message_transition_rule with check_queued_message_transition in queued_message::queued_transition_preserves_the_exact_dispatch_fence
}

} // verus!
