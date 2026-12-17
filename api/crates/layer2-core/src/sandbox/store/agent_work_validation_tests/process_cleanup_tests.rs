use super::*;
use layer3_adapter::wire::v4::{StopAgentReceipt, StopAgentResponse};

#[test]
fn stop_requires_the_exact_receipt_and_proof_that_the_slot_is_empty() {
    let (current, tree, mutation, receipt) = stopped_projection(None);
    let validate = |reply: &StopAgentResponse| {
        mutation.validate_stopped(&current, &tree, current.conversation.last_seq, reply)
    };
    assert_eq!(validate(&receipt), Ok(()));
    let mut wrong_effect = receipt.clone();
    wrong_effect.receipt.rt_op_id = "stop-for-a-different-operation".into();
    assert_eq!(validate(&wrong_effect), Err(SandboxStoreError::Conflict));
    let mut wrong_slot = receipt.clone();
    wrong_slot.receipt.slot = layer3_adapter::AgentSlot::new("agt_other");
    assert_eq!(validate(&wrong_slot), Err(SandboxStoreError::Conflict));
    let mut still_running = receipt;
    still_running.receipt.live_processes = 1;
    assert_eq!(validate(&still_running), Err(SandboxStoreError::Conflict));
}

#[test]
fn stop_preserves_an_indeterminate_open_and_rejects_a_stale_receipt_fence() {
    let debt = AgentCleanupDebt::open("uncertain-open".into(), "b".repeat(64));
    let (current, tree, mutation, mut receipt) = stopped_projection(Some(debt.clone()));
    assert_eq!(mutation.agent.work.cleanup_debt, vec![debt]);
    assert_eq!(
        mutation.validate_stopped(&current, &tree, current.conversation.last_seq, &receipt),
        Ok(())
    );
    let mut lost_debt = mutation.clone();
    lost_debt.agent.work.cleanup_debt.clear();
    assert_eq!(
        lost_debt.validate_stopped(&current, &tree, current.conversation.last_seq, &receipt),
        Err(SandboxStoreError::Conflict)
    );
    receipt.authority_fence -= 1;
    assert_eq!(
        mutation.validate_stopped(&current, &tree, current.conversation.last_seq, &receipt),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn startup_does_not_accept_a_stop_receipt_for_the_same_agent() {
    let (mut current, tree, mutation, receipt) = stopped_projection(None);
    current.status = AgentStatus::Starting;
    let mut lease = current.operation_lease().unwrap().clone();
    lease.op_kind = MajorOpKind::StartAgent;
    current.hydrate_operation_lease(Some(lease));
    assert_eq!(
        mutation.validate_stopped(&current, &tree, current.conversation.last_seq, &receipt),
        Err(SandboxStoreError::Conflict)
    );
}

pub(super) fn stopped_projection(
    debt: Option<AgentCleanupDebt>,
) -> (Agent, Worktree, AgentWorkMutation, StopAgentResponse) {
    let (mut current, tree) = claimed_operation(
        MajorOpKind::StopAgent,
        AgentStatus::Stopping,
        WorktreeStatus::Ready,
    );
    current.requested_stop_reason = Some(AgentStopReason::Owner);
    current.work.cleanup_debt.extend(debt);
    stop_projection(current, tree)
}

pub(super) fn stop_projection(
    current: Agent,
    tree: Worktree,
) -> (Agent, Worktree, AgentWorkMutation, StopAgentResponse) {
    let lease = current.operation_lease().unwrap();
    let receipt = StopAgentResponse::new(
        lease.op_fence,
        StopAgentReceipt {
            rt_op_id: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("stop_agent")
                .to_string(),
            slot: layer3_adapter::AgentSlot::new(current.id.as_str()),
            live_processes: 0,
        },
    );
    let mut stopped = current.clone();
    let mut logs = stopped.settle_owner_stop(AT).unwrap();
    stopped.work.settle(AT.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            AT.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    logs.push(AgentLogKind::Stopped {
        reason: AgentStopReason::Owner.as_str().into(),
    });
    stopped.conversation.last_seq += logs.len() as u64;
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: stopped,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Stopping,
            to: AgentStatus::Stopped,
        }),
        agent_logs: logs,
    };
    (current, tree, mutation, receipt)
}
