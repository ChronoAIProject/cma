use crate::agent_operation_delivery::operation_delivery_action_rule;

verus! {

pub open spec fn agent_input_idle_rule(activity: AgentInputActivity, queue: &[QueuedAgentMessage], result: bool) -> bool {
    result <==> {
        &&& activity.status is Ready
        &&& activity.work_settled
        &&& !activity.stop_requested
        &&& activity.active_turn is None
        &&& forall|i: int| 0 <= i < queue@.len() ==> (#[trigger] queue@[i]).state is Delivered
        &&& match activity.first_message {
            Some(state) => state is Completed || state is Failed,
            None => true,
        }
        &&& match activity.operation {
            Some(state) => operation_delivery_action_rule(state, OperationDeliveryAction::HoldDispatch, false),
            None => true,
        }
    }
}

}
