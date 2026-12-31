use cma_conversation_service::operation_outcome::rules::WriteReply;
use cma_conversation_service::operation_queue::rules::*;

#[test]
fn queue_requires_current_parent_and_exact_fifo_head() {
    let agent = AgentBinding {
        sandbox: "a",
        owner: "x",
    };
    let parent = Parent {
        sandbox: "a",
        owner: "x",
        status: SandboxStatus::Active,
    };
    assert_eq!(queue_parent(agent, parent), ParentGate::Current);
    assert_eq!(
        queue_parent(
            agent,
            Parent {
                owner: "y",
                status: SandboxStatus::Paused,
                ..parent
            }
        ),
        ParentGate::Missing
    );
    assert_eq!(
        queue_parent(
            agent,
            Parent {
                sandbox: "b",
                ..parent
            }
        ),
        ParentGate::Missing
    );
    assert_eq!(
        queue_parent(
            agent,
            Parent {
                status: SandboxStatus::Paused,
                ..parent
            }
        ),
        ParentGate::Inactive
    );
    let idle = Dispatch {
        status: AgentStatus::Ready,
        active_turn: None,
        settled: true,
        stop_requested: false,
        delivery: None,
    };
    let row = Item {
        sequence: 4,
        state: QueuedMessageState::Queued,
        payload: "p",
        fenced_at: None,
    };
    let earlier = Item {
        sequence: 3,
        state: QueuedMessageState::Delivered,
        ..row
    };
    assert_eq!(
        queue_positions(&[earlier, row, row], 4),
        Positions {
            first: Some(1),
            requested: Some(1)
        }
    );
    assert_eq!(
        queue_dispatch(idle, &[earlier, row], 4),
        DispatchPlan::Fence(1)
    );
    assert_eq!(
        queue_dispatch(idle, &[Item { sequence: 4, ..earlier }, row], 4),
        DispatchPlan::Fence(0)
    );
    assert_eq!(queue_dispatch(idle, &[earlier], 4), DispatchPlan::Absent);
    assert_eq!(queue_dispatch(idle, &[row], 3), DispatchPlan::Conflict);
    assert_eq!(
        queue_dispatch(
            idle,
            &[
                Item {
                    state: QueuedMessageState::RecoveryRequired,
                    ..earlier
                },
                row
            ],
            4
        ),
        DispatchPlan::Conflict
    );
    assert_eq!(
        queue_dispatch(
            Dispatch {
                delivery: Some(AgentOperationDelivery::RecoveryRequired),
                ..idle
            },
            &[row],
            4
        ),
        DispatchPlan::Conflict
    );
    assert_eq!(
        queue_dispatch(
            Dispatch {
                stop_requested: true,
                ..idle
            },
            &[],
            4
        ),
        DispatchPlan::Conflict
    );
    assert_eq!(
        queue_dispatch(
            Dispatch {
                status: AgentStatus::Working,
                ..idle
            },
            &[],
            4
        ),
        DispatchPlan::Status
    );
}

#[test]
fn queue_settlement_requires_the_original_row() {
    let fenced = Item {
        sequence: 4,
        state: QueuedMessageState::DispatchFenced,
        payload: "p",
        fenced_at: Some("time"),
    };
    let recovering = Item { state: QueuedMessageState::RecoveryRequired, ..fenced };
    let already_queued = Item { state: QueuedMessageState::Queued, ..fenced };
    assert_eq!(queue_settlement(&[fenced], None, WriteReply::Confirmed), QueueSettlement::Skip);
    assert_eq!(queue_settlement(&[fenced], Some(5), WriteReply::Confirmed), QueueSettlement::Missing);
    assert_eq!(queue_settlement(&[already_queued, fenced], Some(4), WriteReply::Confirmed), QueueSettlement::Replaced);
    assert_eq!(queue_settlement(&[recovering], Some(4), WriteReply::Unwritten), QueueSettlement::Replaced);
    assert_eq!(queue_settlement(&[recovering], Some(4), WriteReply::Ambiguous), QueueSettlement::Replaced);
    assert_eq!(queue_settlement(&[recovering], Some(4), WriteReply::Confirmed), QueueSettlement::Deliver(0));
    assert_eq!(queue_settlement(&[fenced], Some(4), WriteReply::Unwritten), QueueSettlement::Retry(0));
    assert_eq!(queue_settlement(&[fenced], Some(4), WriteReply::Ambiguous), QueueSettlement::Recover(0));
}

#[test]
fn queue_sequences_preserve_both_overflow_refusals() {
    use cma_conversation_service::operation_queue::rules::{queue_sequences, QueueSequenceError};

    assert_eq!(queue_sequences(0), Ok((1, 2)));
    assert_eq!(queue_sequences(34), Ok((35, 36)));
    assert_eq!(queue_sequences(u64::MAX - 2), Ok((u64::MAX - 1, u64::MAX)));
    assert_eq!(queue_sequences(u64::MAX - 1), Err(QueueSequenceError::TurnOverflow));
    assert_eq!(queue_sequences(u64::MAX), Err(QueueSequenceError::OperationOverflow));
}
