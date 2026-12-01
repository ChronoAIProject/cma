use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{plan_agent_log_capacity_failure, AGENT_LOG_CAPACITY_FAILURE};
use layer2_core::sandbox::AgentPreparationStage;

fn lease(operation: MajorOpKind) -> ActiveOpLease {
    let admitted_at = i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap();
    ActiveOpLease::successor(
        None,
        "fixture-capacity-settlement".into(),
        operation,
        "worker".into(),
        admitted_at * 1000,
    )
    .unwrap()
}

fn fixture(operation: MajorOpKind) -> (Agent, Worktree) {
    let mut current = conversation_agent_for_rules("agt_capacity_settlement");
    current = ready_publication_claim(current, "retained-conversation");
    current.hydrate_operation_lease(Some(lease(operation)));
    current.conversation.last_seq = 10_000;
    let (mut worktree, _) = worktree_and_agent(&current.sandbox_id);
    worktree.id = current.worktree_id.clone();
    worktree.agent_id = Some(current.id.clone());
    worktree.workspace_id = current.workspace_id.clone();
    worktree.owner = current.owner.clone();
    worktree.status = WorktreeStatus::Ready;
    (current, worktree)
}

#[test]
fn capacity_failure_proposal_releases_only_claimed_work_and_retains_conversation() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let (mut current, worktree) = fixture(MajorOpKind::Turn);
        current.status = status;
        current.conversation.active_turn = (status != AgentStatus::Ready).then_some(9_950);
        let fence = current.operation_lease().unwrap().op_fence;
        let publication =
            plan_agent_log_capacity_failure(&current, &worktree, "worker", fence, None, NOW)
                .unwrap();
        let failed = &publication.agent;
        assert_eq!(
            publication_capacity(&current, &publication),
            AppendCapacity::StopOrFailure
        );
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            AGENT_LOG_CAPACITY_FAILURE
        );
        assert_eq!(publication.expected_agent_revision, current.revision);
        assert_eq!(publication.holder, "worker");
        assert_eq!(publication.fence, fence);
        assert!(failed.operation_lease().is_none());
        assert_eq!(failed.operation_fence(), fence);
        assert_eq!(failed.work.receipts, current.work.receipts);
        assert_eq!(failed.work.cleanup_debt, current.work.cleanup_debt);
        assert_eq!(failed.work.next_fence, current.work.next_fence);
        let mut expected_conversation = current.conversation.clone();
        expected_conversation.last_seq += 1;
        assert_eq!(failed.conversation, expected_conversation);
        assert_eq!(failed.ready_at, current.ready_at);
        assert!(failed.stopped_at.is_none());
        assert!(failed.deleted_at.is_none());
        assert!(publication.worktree.is_none());
        failed.validate_conversation().unwrap();
        let mut decoded: Agent =
            serde_json::from_value(serde_json::to_value(failed).unwrap()).unwrap();
        assert!(decoded.operation_lease().is_none());
        assert_eq!(decoded.operation_fence(), 0);
        decoded.hydrate_operation_fence(fence);
        assert_eq!(decoded, *failed);
        assert!(matches!(
            &publication.agent_logs[..],
            [AgentLogKind::LifecycleCapacityExhausted { failure }]
                if Some(failure) == failed.failure.as_ref()
        ));
        assert!(matches!(
            publication.sandbox_event.as_ref(),
            Some(SandboxEventKind::AgentStatusChanged { agent_id, from, to: AgentStatus::Failed })
                if agent_id == &current.id && *from == status
        ));
    }
}

#[test]
fn capacity_failure_proposal_refuses_expiry_wrong_fence_cleanup_and_lineage_changes() {
    let (current, worktree) = fixture(MajorOpKind::Turn);
    let fence = current.operation_lease().unwrap().op_fence;
    for (holder, value, at) in [
        ("other", fence, NOW),
        ("worker", fence + 1, NOW),
        ("worker", fence, MINUTE),
    ] {
        assert!(matches!(
            plan_agent_log_capacity_failure(&current, &worktree, holder, value, None, at),
            Err(SandboxStoreError::Conflict)
        ));
    }
    for variant in 0..8 {
        let mut current = current.clone();
        let mut worktree = worktree.clone();
        match variant {
            0 => current.hydrate_operation_lease(Some(lease(MajorOpKind::StopAgent))),
            1 => current.requested_stop_reason = Some(AgentStopReason::Owner),
            2 => current.status = AgentStatus::Stopped,
            3 => current.hydrate_operation_lease(None),
            4 => current.updated_at = MINUTE.into(),
            5 => worktree.owner = SubjectId("other-owner".into()),
            6 => worktree.status = WorktreeStatus::Removing,
            _ => current.revision = u64::MAX,
        }
        assert!(
            matches!(
                plan_agent_log_capacity_failure(&current, &worktree, "worker", fence, None, NOW),
                Err(SandboxStoreError::Conflict)
            ),
            "variant {variant}"
        );
    }
}

#[test]
fn capacity_failure_proposal_can_fail_unfinished_worktree_without_removing_it() {
    let (mut current, mut worktree) = fixture(MajorOpKind::StartAgent);
    current.status = AgentStatus::Starting;
    current.ready_at = None;
    current.conversation.conversation_id = None;
    current.conversation.runtime_generation = None;
    worktree.status = WorktreeStatus::Creating;
    let fence = current.operation_lease().unwrap().op_fence;
    let stage = AgentPreparationStage::AddWorktree;
    assert!(matches!(
        plan_agent_log_capacity_failure(&current, &worktree, "worker", fence, None, NOW),
        Err(SandboxStoreError::Conflict)
    ));
    let publication =
        plan_agent_log_capacity_failure(&current, &worktree, "worker", fence, Some(stage), NOW)
            .unwrap();
    let changed = publication.worktree.unwrap();
    assert_eq!(changed.expected_revision, worktree.revision);
    assert_eq!(changed.worktree.status, WorktreeStatus::Failed);
    assert_eq!(changed.worktree.path, worktree.path);
    assert_eq!(publication.agent.work.receipts, current.work.receipts);
    assert!(matches!(
        &publication.agent_logs[..],
        [AgentLogKind::InitialPreparationFailed { stage: observed, failure }]
            if *observed == stage && failure.class == AGENT_LOG_CAPACITY_FAILURE
    ));
}
