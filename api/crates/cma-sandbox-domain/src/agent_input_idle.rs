//! Decide whether retained Agent work leaves the conversation idle for input.

use crate::agent_operation_delivery::{
    permits_operation_delivery, AgentOperationDelivery, OperationDeliveryAction,
};
use crate::first_message_shape::FirstMessageDelivery;
use crate::queued_message::{QueuedAgentMessage, QueuedMessageState};
use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_input_idle_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentInputActivity {
    pub status: AgentStatus,
    pub work_settled: bool,
    pub stop_requested: bool,
    pub active_turn: Option<u64>,
    pub first_message: Option<FirstMessageDelivery>,
    pub operation: Option<AgentOperationDelivery>,
}

// Rule — Input needs a ready Agent, settled work, a delivered queue and no unresolved first message or dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_input_idle_rule(activity, queue, result)))]
pub fn agent_input_idle(activity: AgentInputActivity, queue: &[QueuedAgentMessage]) -> bool {
    if !matches!(activity.status, AgentStatus::Ready)
        || !activity.work_settled
        || activity.stop_requested
        || activity.active_turn.is_some()
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            activity.status is Ready,
            activity.work_settled,
            !activity.stop_requested,
            activity.active_turn is None,
            index <= queue.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] queue@[i]).state is Delivered,
        decreases queue.len() - index,
    ))]
    while index < queue.len() {
        if !matches!(queue[index].state, QueuedMessageState::Delivered) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(queue@[index as int].state is Delivered));
                assert(!(forall|i: int| 0 <= i < queue@.len() ==> (#[trigger] queue@[i]).state is Delivered));
            }
            return false;
        }
        index += 1;
    }

    matches!(
        activity.first_message,
        None | Some(FirstMessageDelivery::Completed | FirstMessageDelivery::Failed)
    ) && match activity.operation {
        Some(state) => !permits_operation_delivery(state, OperationDeliveryAction::HoldDispatch),
        None => true,
    }
}
