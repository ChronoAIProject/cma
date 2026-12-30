use super::memory::lifecycle_tests::{bootstrap_request, fixture};
use super::receipt_tests::open_request;
use crate::wire::{v4::*, FencedReceipt, FencedRequest};
use crate::{AdapterError, AgentSlot, SandboxAdapter};

fn fenced<T>(receiver: &RuntimeIdentity, payload: T) -> FencedRequest<T> {
    FencedRequest::new_v4(
        3,
        payload,
        MutationProvenance {
            originating_fence: 3,
            runtime: receiver.clone(),
            workspace_id: Some("workspace-id".into()),
        },
    )
}

#[tokio::test]
async fn absent_cleanup_targets_return_exact_receipts_and_replay() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "cleanup-bootstrap"))
        .await
        .unwrap();
    let slot = AgentSlot::new("agent-absent");
    let stop = fenced(
        &receiver,
        StopAgentPayload {
            rt_op_id: "a".repeat(64),
            slot: slot.clone(),
        },
    );
    let purge = fenced(
        &receiver,
        PurgeAgentSlotPayload {
            rt_op_id: "b".repeat(64),
            slot: slot.clone(),
            worktree: Some(WorktreeTarget {
                workspace: "main".into(),
                name: slot.as_str().into(),
            }),
        },
    );
    let stopped = FencedReceipt::new(
        3,
        StopAgentReceipt {
            rt_op_id: stop.request.rt_op_id.clone(),
            slot: slot.clone(),
            live_processes: 0,
        },
    );
    let purged = FencedReceipt::new(
        3,
        PurgeAgentSlotReceipt {
            rt_op_id: purge.request.rt_op_id.clone(),
            slot,
        },
    );
    for _ in 0..2 {
        assert_eq!(adapter.stop_agent(&handle, &stop).await.unwrap(), stopped);
        assert_eq!(
            adapter.purge_agent_slot(&handle, &purge).await.unwrap(),
            purged
        );
    }
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(
        snapshot.homes.is_empty() && snapshot.worktrees.is_empty() && snapshot.agents.is_empty()
    );
}

#[tokio::test]
async fn absent_cleanup_does_not_bypass_identity_or_live_resource_checks() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "cleanup-bootstrap"))
        .await
        .unwrap();
    for (operation, slot) in [
        ("bad-operation".into(), "absent"),
        ("a".repeat(64), ".hidden"),
    ] {
        let stop = fenced(
            &receiver,
            StopAgentPayload {
                rt_op_id: operation,
                slot: AgentSlot::new(slot),
            },
        );
        assert!(matches!(
            adapter.stop_agent(&handle, &stop).await,
            Err(AdapterError::Rejected(_))
        ));
    }

    let open = open_request(&receiver);
    let receipt = adapter.open_agent_complete(&handle, &open).await.unwrap();
    let recorded = backend.snapshot(&handle).await.unwrap();
    let purge = fenced(
        &receiver,
        PurgeAgentSlotPayload {
            rt_op_id: "b".repeat(64),
            slot: AgentSlot::new("different-agent"),
            worktree: Some(open.request.resources.worktree),
        },
    );
    assert!(matches!(
        adapter.purge_agent_slot(&handle, &purge).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), recorded);
    assert_eq!(
        recorded.agents[&receipt.receipt.resources.agent_id],
        receipt.receipt.conversation_id
    );
}
