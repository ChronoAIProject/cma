use super::*;
use crate::sandbox::native_prepared::{complete_step, prepare_step_at_fence};
use layer3_adapter::wire::v4::{
    MutationProvenance, RuntimeIdentity, StopAgentPayload, StopAgentRequest,
};

async fn prepare_on_am_a(
    harness: &Harness,
    pools: &Arc<Pools>,
) -> (Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>, WarmSandbox, u64) {
    let am_a = adapter(harness, pools.clone());
    let mut record = reservation(harness).await;
    let mut fence = 1_u64;
    let mut open_fence = None;
    for _ in 0..20 {
        fence += 1;
        let had_conversation = record.workspaces[0].agents[0].conversation_id.is_some();
        record = prepare_step_at_fence(am_a.as_ref(), "test", &record, &policy(), fence)
            .await
            .unwrap();
        record = persist(harness, record).await;
        if !had_conversation && record.workspaces[0].agents[0].conversation_id.is_some() {
            open_fence = Some(fence);
        }
        if record.state == WarmSandboxState::Ready {
            return (am_a, record, open_fence.expect("open_agent_complete fence"));
        }
    }
    panic!("prepared native VCT hierarchy did not become Ready on AM A");
}

#[tokio::test]
async fn prepared_ready_health_succeeds_on_same_am_and_cold_cross_am_without_reconnect() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (am_a, record, mut fence) = prepare_on_am_a(&harness, &pools).await;

    // 1. Same-AM replica check at next preparation lease fence.
    fence += 1;
    let same_am = prepare_step_at_fence(am_a.as_ref(), "test", &record, &policy(), fence)
        .await
        .unwrap();
    assert_eq!(same_am, record);

    // 2. Cold cross-AM replica (empty adapter state, zero attachment receipts, no Agent owner)
    // stays Ready across successive advancing lease fences without WebSocket attachment.
    let (am_b, probe_b) = coherent(&harness, pools.clone(), Observation::Exact);
    let before = harness.backend.requests().await.len();
    for _ in 0..2 {
        fence += 1;
        let cross_am = prepare_step_at_fence(am_b.as_ref(), "test", &record, &policy(), fence)
            .await
            .unwrap();
        assert_eq!(cross_am, record);
    }
    assert_eq!(probe_b.inspections.load(Ordering::SeqCst), 2);
    assert_eq!(probe_b.session_checks.load(Ordering::SeqCst), 2);
    assert_eq!(probe_b.reconnects.load(Ordering::SeqCst), 0);
    assert_eq!(
        harness.backend.requests().await[before..]
            .iter()
            .filter(|(_, frame)| matches!(frame, RequestFrame::PreparedAgentStatus(_)))
            .count(),
        2
    );

    // 3. After cold AM B validated at `fence`, a delayed AM A probe at `fence - 1`
    //    (still above the original open mutation fence!) is rejected as stale.
    let delayed_a = prepare_step_at_fence(am_a.as_ref(), "test", &record, &policy(), fence - 1)
        .await
        .unwrap_err();
    assert!(
        matches!(&delayed_a, AdapterError::Rejected(msg) if msg.starts_with("prepared_agent_stale_fence:")),
        "expected prepared_agent_stale_fence rejection, got {delayed_a:?}"
    );
}

#[tokio::test]
async fn prepared_ready_health_rejects_stale_fence_changed_conversation_dead_agent_and_boot_change()
{
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (_am_a, record, open_fence) = prepare_on_am_a(&harness, &pools).await;
    let (am_b, probe_b) = coherent(&harness, pools.clone(), Observation::Exact);

    // 1. Stale preparation lease fence (< open_fence) fails closed without certifying Ready.
    let stale =
        prepare_step_at_fence(am_b.as_ref(), "test", &record, &policy(), open_fence - 1).await;
    assert!(
        matches!(&stale, Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_stale_fence:")),
        "expected prepared_agent_stale_fence, got {stale:?}"
    );
    assert_eq!(
        complete_step(&record, None, stale.map(|r| (r, None)))
            .0
            .state,
        WarmSandboxState::Retiring
    );
    assert_eq!(probe_b.session_checks.load(Ordering::SeqCst), 1);
    assert_eq!(probe_b.reconnects.load(Ordering::SeqCst), 0);

    // 2. Wrong/changed conversation fails closed without certifying Ready.
    let mut wrong_conversation = record.clone();
    wrong_conversation.workspaces[0].agents[0].conversation_id =
        Some("changed-conversation-id".into());
    let wrong = prepare_step_at_fence(
        am_b.as_ref(),
        "test",
        &wrong_conversation,
        &policy(),
        open_fence + 1,
    )
    .await;
    assert!(
        matches!(&wrong, Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_session_mismatch:")),
        "expected prepared_agent_session_mismatch, got {wrong:?}"
    );
    assert_eq!(
        complete_step(&wrong_conversation, None, wrong.map(|r| (r, None)))
            .0
            .state,
        WarmSandboxState::Retiring
    );
    assert_eq!(probe_b.session_checks.load(Ordering::SeqCst), 2);
    assert_eq!(probe_b.reconnects.load(Ordering::SeqCst), 0);

    // 3. Dead/stopped Agent retires cleanly (never certifies Ready or reattaches).
    let runtime = record.runtime.as_ref().unwrap();
    let handle = RuntimeHandle::new(&runtime.runtime_id);
    let home_identity = record
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let slot = AgentSlot::new(record.workspaces[0].agents[0].id.as_str());
    let stop = StopAgentRequest::new_v4(
        open_fence + 2,
        StopAgentPayload {
            rt_op_id: "3".repeat(64),
            slot: slot.clone(),
        },
        MutationProvenance {
            originating_fence: open_fence + 2,
            runtime: RuntimeIdentity {
                sandbox_id: record.id.to_string(),
                generation: 1,
                home_identity: home_identity.clone(),
                boot_id: runtime.boot_id.clone().unwrap(),
            },
            workspace_id: Some(record.workspaces[0].id.to_string()),
        },
    );
    harness.backend.stop_agent(&handle, &stop).await.unwrap();
    let dead =
        prepare_step_at_fence(am_b.as_ref(), "test", &record, &policy(), open_fence + 3).await;
    assert_eq!(
        complete_step(&record, None, dead.map(|r| (r, None)))
            .0
            .state,
        WarmSandboxState::Retiring
    );
    // Directly querying PreparedAgentStatus on the dead slot also fails closed.
    let direct_dead = am_b
        .prepared_agent_status(
            &handle,
            &layer3_adapter::PreparedAgentStatusRequest {
                sandbox_id: record.id.to_string(),
                generation: 1,
                home_identity,
                boot_id: runtime.boot_id.clone().unwrap(),
                workspace_id: record.workspaces[0].id.to_string(),
                slot,
                open_rt_op_id: layer2_core::operation_keys::DeterministicKeyTree::new(
                    record.id.as_str(),
                    format!("native-preparation:{}", record.id),
                    1,
                )
                .supervisor_operation_key("open_agent_complete")
                .to_string(),
                conversation_id: layer3_adapter::ConversationId::new(
                    record.workspaces[0].agents[0]
                        .conversation_id
                        .as_deref()
                        .unwrap(),
                ),
                authority_fence: open_fence + 3,
            },
        )
        .await;
    assert!(
        matches!(&direct_dead, Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_unavailable:")),
        "expected prepared_agent_unavailable after stop_agent terminal receipt, got {direct_dead:?}"
    );

    // 4. Changed boot retires cleanly on cold AM B.
    harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    let rebooted = prepare_step_at_fence(am_b.as_ref(), "test", &record, &policy(), open_fence + 4)
        .await
        .unwrap();
    assert_eq!(rebooted.state, WarmSandboxState::Retiring);
    assert_eq!(probe_b.reconnects.load(Ordering::SeqCst), 0);
}
