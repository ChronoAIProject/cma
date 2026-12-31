use cma_sandbox_domain::agent_input_idle::{agent_input_idle, AgentInputActivity};
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_agent_input_idle(activity: AgentInputActivity, queue: &[QueuedAgentMessage]) {
    let idle = agent_input_idle(activity, queue);
    assert(idle ==> activity.status is Ready && activity.work_settled && !activity.stop_requested && activity.active_turn is None);
    assert(idle ==> forall|i: int| 0 <= i < queue@.len() ==> (#[trigger] queue@[i]).state is Delivered);
    assert(idle ==> match activity.first_message {
        Some(delivery) => delivery is Completed || delivery is Failed,
        None => true,
    });
    assert(idle ==> match activity.operation {
        Some(delivery) => !(delivery is DispatchFenced || delivery is RecoveryRequired),
        None => true,
    });

    let ready = AgentInputActivity {
        status: AgentStatus::Ready,
        work_settled: true,
        stop_requested: false,
        active_turn: None,
        first_message: Some(FirstMessageDelivery::Failed),
        operation: Some(AgentOperationDelivery::WriteConfirmed),
    };
    let empty: &[QueuedAgentMessage] = &[];
    let accepted = agent_input_idle(ready, empty);
    assert(accepted); // checks agent_input_idle_rule with agent_input_idle_client::check_agent_input_idle in agent_input_idle_boundary::idle_requires_all_retained_input_to_be_settled
    let unresolved = AgentInputActivity {
        operation: Some(AgentOperationDelivery::RecoveryRequired),
        ..ready
    };
    let refused = agent_input_idle(unresolved, empty);
    assert(!refused);
}

}
