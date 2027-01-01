use cma_sandbox_domain::agent_input_idle::{agent_input_idle, AgentInputActivity};
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::queued_message::{QueuedAgentMessage, QueuedMessageState};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn idle_requires_all_retained_input_to_be_settled() {
    let ready = AgentInputActivity {
        status: AgentStatus::Ready,
        work_settled: true,
        stop_requested: false,
        active_turn: None,
        first_message: Some(FirstMessageDelivery::Failed),
        operation: Some(AgentOperationDelivery::WriteConfirmed),
    };
    let at = "2026-01-01T00:00:00Z".to_owned();
    let mut delivered = QueuedAgentMessage::new(1, "first".to_owned(), at.clone()).unwrap();
    delivered.state = QueuedMessageState::Delivered;
    delivered.dispatch_fenced_at = Some(at.clone());
    let queued = QueuedAgentMessage::new(2, "second".to_owned(), at).unwrap();
    let queue = [delivered, queued];

    assert!(agent_input_idle(ready, &[]));
    assert!(agent_input_idle(ready, &queue[..1]));
    assert!(!agent_input_idle(ready, &queue));
    for activity in [
        AgentInputActivity {
            status: AgentStatus::Working,
            ..ready
        },
        AgentInputActivity {
            work_settled: false,
            ..ready
        },
        AgentInputActivity {
            stop_requested: true,
            ..ready
        },
        AgentInputActivity {
            active_turn: Some(1),
            ..ready
        },
        AgentInputActivity {
            first_message: Some(FirstMessageDelivery::ExecutionObserved),
            ..ready
        },
        AgentInputActivity {
            operation: Some(AgentOperationDelivery::DispatchFenced),
            ..ready
        },
        AgentInputActivity {
            operation: Some(AgentOperationDelivery::RecoveryRequired),
            ..ready
        },
    ] {
        assert!(!agent_input_idle(activity, &queue[..1]));
    }
    let without_current_operation = AgentInputActivity {
        operation: None,
        ..ready
    };
    assert!(agent_input_idle(without_current_operation, &queue[..1]));
    assert!(!agent_input_idle(without_current_operation, &queue));
}
