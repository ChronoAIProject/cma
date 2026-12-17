use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{plan_agent_log_capacity_failure, AGENT_LOG_CAPACITY_FAILURE};
use layer2_core::sandbox::AgentPreparationStage;

fn fixture() -> (Agent, Worktree) {
    let mut current = conversation_agent_for_rules("agt_capacity_settlement");
    current = ready_publication_claim(current, "retained-conversation");
    current.work.settle(NOW.into());
    current.hydrate_operation_lease(Some(operation(MajorOpKind::Turn)));
    current.conversation.last_seq = 10_000;
    let (mut worktree, _) = worktree_and_agent(&current.sandbox_id);
    worktree.id = current.worktree_id.clone();
    worktree.agent_id = Some(current.id.clone());
    worktree.workspace_id = current.workspace_id.clone();
    worktree.owner = current.owner.clone();
    worktree.status = WorktreeStatus::Ready;
    (current, worktree)
}

fn operation(kind: MajorOpKind) -> ActiveOpLease {
    let millis =
        |time| i64::try_from(layer2_core::seconds_from_rfc3339(time).unwrap()).unwrap() * 1_000;
    let mut lease = ActiveOpLease::successor(
        None,
        "capacity-operation".into(),
        kind,
        "worker".into(),
        millis(NOW),
    )
    .unwrap();
    lease.lease_until_ms = millis(MINUTE);
    lease
}

#[test]
fn capacity_failure_proposal_releases_only_claimed_work_and_retains_conversation() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let (mut current, worktree) = fixture();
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
        assert!(failed.work.is_settled());
        assert!(failed.operation_lease().is_none());
        assert!(!failed.work.skill_is_due(TWO_MINUTES));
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
        let mut stored = crate::store::agents::agent_document(failed).unwrap();
        stored.insert("op_lease", doc! {"op_fence": i64::try_from(fence).unwrap()});
        let decoded = crate::store::agents::read_agent(&stored).unwrap();
        assert_eq!(decoded, *failed);
        assert_eq!(decoded.operation_fence(), fence);
        assert!(decoded.operation_lease().is_none());
        assert!(!decoded.work.skill_is_due(TWO_MINUTES));
        assert!(matches!(&publication.agent_logs[..],
            [AgentLogKind::LifecycleCapacityExhausted { failure }]
            if failure.class == AGENT_LOG_CAPACITY_FAILURE));
    }
}

#[test]
fn capacity_failure_proposal_refuses_expiry_wrong_fence_cleanup_and_lineage_changes() {
    let (current, worktree) = fixture();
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
            0 => current.hydrate_operation_lease(Some(operation(MajorOpKind::StopAgent))),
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
    let (mut current, mut worktree) = fixture();
    current.status = AgentStatus::Starting;
    current.ready_at = None;
    current.hydrate_operation_lease(Some(operation(MajorOpKind::StartAgent)));
    current.conversation.conversation_id = None;
    current.conversation.runtime_generation = None;
    worktree.status = WorktreeStatus::Creating;
    let fence = current.operation_lease().unwrap().op_fence;
    let publication = plan_agent_log_capacity_failure(
        &current,
        &worktree,
        "worker",
        fence,
        Some(AgentPreparationStage::OpenConversation),
        NOW,
    )
    .unwrap();
    let changed = publication.worktree.unwrap();
    assert_eq!(changed.expected_revision, worktree.revision);
    assert_eq!(changed.worktree.status, WorktreeStatus::Failed);
    assert_eq!(changed.worktree.path, worktree.path);
    assert_eq!(publication.agent.work.receipts, current.work.receipts);
    assert!(matches!(&publication.agent_logs[..],
        [AgentLogKind::InitialPreparationFailed { stage: AgentPreparationStage::OpenConversation, failure }]
        if failure.class == AGENT_LOG_CAPACITY_FAILURE));
}
