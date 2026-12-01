use super::*;

#[test]
fn capacity_retry_matches_the_exact_tail_used_by_numbered_control() {
    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        for head in [30, NORMAL_AGENT_LOG_ENTRIES, NORMAL_AGENT_LOG_ENTRIES + 1] {
            let mut current = fixture(kind);
            current.conversation.last_seq = head;
            let lease = current.operation_lease().unwrap();
            let tail = retained_tail(&current);
            let via_capacity =
                plan(&current, lease, Some(&tail), Some(&tail), NOW, MINUTE).unwrap();
            let via_control = AgentWorkMutation::plan_scoped_retry(
                &current,
                lease,
                Some(&tail),
                Some(&tail),
                NOW,
                MINUTE,
            )
            .unwrap();
            assert_eq!(via_capacity.agent, via_control.agent);
            assert_eq!(via_capacity.agent_logs, via_control.agent_logs);
            assert_eq!(
                via_capacity.expected_agent_revision,
                via_control.expected_agent_revision
            );
            assert!(via_capacity.agent_logs.is_empty());
            assert_eq!(via_capacity.agent.work.attempts, current.work.attempts + 1);
            assert_eq!(via_capacity.agent.conversation.last_seq, head);
            assert_eq!(via_capacity.agent.status, current.status);
            assert_eq!(via_capacity.agent.operation_lease(), Some(lease));
            assert_eq!(via_capacity.agent.work.ready_at, MINUTE);
        }
    }
}

#[test]
fn capacity_retry_requires_a_qualified_refusal_and_a_complete_observation() {
    let current = fixture(MajorOpKind::StopAgent);
    let lease = current.operation_lease().unwrap();
    let tail = retained_tail(&current);

    let mut wrong_class = capacity_failure();
    wrong_class.class = "agent_runtime_unavailable".into();
    let mut wrong_detail = capacity_failure();
    wrong_detail.detail.push('!');
    for invalid in [wrong_class, wrong_detail] {
        assert!(matches!(
            AgentWorkMutation::plan_scoped_capacity_retry(
                &current,
                lease,
                (Some(&tail), Some(&tail)),
                &invalid,
                NOW,
                MINUTE,
            ),
            Err(SandboxStoreError::Conflict)
        ));
    }
    let mut wrong_id = tail.clone();
    wrong_id.agent_id = AgentId("agt_other".into());
    let mut wrong_seq = tail.clone();
    wrong_seq.seq -= 1;
    for invalid in [&wrong_id, &wrong_seq] {
        assert!(matches!(
            plan(&current, lease, Some(invalid), Some(invalid), NOW, MINUTE),
            Err(SandboxStoreError::SequenceConflict)
        ));
    }
    assert!(matches!(
        plan(&current, lease, None, None, NOW, MINUTE),
        Err(SandboxStoreError::SequenceConflict)
    ));
    let mut changed = current.clone();
    changed.status = AgentStatus::Ready;
    changed.requested_stop_reason = None;
    assert!(matches!(
        plan(&changed, lease, Some(&tail), Some(&tail), NOW, MINUTE),
        Err(SandboxStoreError::Conflict)
    ));
}
