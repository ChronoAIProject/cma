use super::*;

#[test]
fn every_unsealed_status_admits_and_preserves_the_fence_high_water() {
    let id = SandboxId("sandbox".into());
    let owner = SubjectId::new("owner");
    let request = RetireRequest {
        sandbox_id: &id,
        owner: &owner,
        op_id: "retire",
        member: "manager",
        now_ms: 1_000,
    };
    let prior = ActiveOpLease::successor(
        None,
        "older".into(),
        MajorOpKind::ProvisionSandbox,
        request.member.into(),
        100,
    )
    .unwrap();
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
    ] {
        let RetireAdmission::Seal(lease) = request.admit(status, Some(&prior)).unwrap() else {
            panic!("unexpected replay from {status:?}");
        };
        assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
        assert_eq!(lease.op_fence, prior.op_fence + 1);
        assert_eq!(lease.op_id, request.op_id);
    }
    for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        assert!(matches!(
            request.admit(status, Some(&prior)).unwrap(),
            RetireAdmission::Replay
        ));
    }
}

#[test]
fn retention_time_rejects_negative_and_overflowing_instants() {
    assert!(matches!(
        retirement_time(-1, Duration::MAX),
        Err(SandboxStoreError::InvalidTransaction(
            "retirement time precedes the epoch"
        ))
    ));
    assert!(matches!(
        retirement_time(i64::MAX, Duration::MAX),
        Err(SandboxStoreError::InvalidTransaction(
            "retirement timestamp overflow"
        ))
    ));
    assert_eq!(
        retirement_time(0, Duration::ZERO).unwrap(),
        "1970-01-01T00:00:00Z"
    );
    assert_eq!(
        retirement_time(1_000, Duration::from_secs(3)).unwrap(),
        "1970-01-01T00:00:04Z"
    );
}

fn starting_agent(at: &str) -> Agent {
    use layer2_core::profiles::{
        AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
    };
    use layer2_core::sandbox::{
        AgentOrigin, AgentWorkState, ConversationState, FirstMessageRecord,
    };
    use layer2_core::{AgentId, AgentProfileId, WorkspaceId, WorktreeId};
    Agent {
        id: AgentId("test-agent".into()),
        workspace_id: WorkspaceId("test-workspace".into()),
        worktree_id: WorktreeId("test-worktree".into()),
        sandbox_id: SandboxId("test-sandbox".into()),
        owner: SubjectId("test-owner".into()),
        creation_key: "test-creation".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("test-profile".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: Default::default(),
        status: AgentStatus::Starting,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 0,
            first_message: Some(
                FirstMessageRecord::new("test-first", "Synthetic first prompt.", at).unwrap(),
            ),
            active_turn: None,
            turn_timeout: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(at.into()),
        failure: None,
        title: None,
        created_at: at.into(),
        updated_at: at.into(),
        ready_at: None,
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

#[test]
fn retiring_a_starting_agent_clears_claimed_work_and_advances_its_fence() {
    use layer2_core::sandbox::{
        AgentOperationDelivery, AgentOperationIntent, AgentOperationRecord,
    };
    let at = "2026-11-01T00:00:00Z";
    let mut agent = starting_agent(at);
    agent.conversation.last_seq = 1;
    agent.conversation.operation = Some(
        AgentOperationRecord::new(
            1,
            1,
            1,
            AgentOperationIntent::SendMessage {
                payload_sha256: "a".repeat(64),
            },
            at.into(),
        )
        .unwrap(),
    );
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let now_ms = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1000;
    let lease = ActiveOpLease::successor(
        None,
        format!("start:{}", agent.id),
        MajorOpKind::StartAgent,
        "test-worker".into(),
        now_ms,
    )
    .unwrap();
    let fence = lease.op_fence;
    agent.hydrate_operation_lease(Some(lease));
    let (terminal, events) = terminal_agent(&agent, at).unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert!(terminal.operation_lease().is_none());
    assert!(terminal.operation_fence() > fence);
    assert!(terminal.work.lease.is_none());
    assert!(terminal.work.next_fence > fence);
    assert!(!terminal.work.owns("test-worker", fence));
    let first = terminal.conversation.first_message.as_ref().unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Failed);
    assert_eq!(first.attempt, 0);
    assert_eq!(
        terminal.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::RuntimeLost
    );
    assert!(events.iter().any(|entry| matches!(
        entry.kind,
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence: 1,
            state: AgentOperationDelivery::RuntimeLost,
            ..
        }
    )));
    assert!(events.iter().any(|entry| matches!(
        entry.kind,
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            ..
        }
    )));
    assert_eq!(terminal.conversation.last_seq, events.last().unwrap().seq);
    assert!(matches!(events.last().unwrap().kind, AgentLogKind::Deleted));
}

#[test]
fn retirement_settles_retried_and_in_flight_first_messages_without_losing_dispatch_evidence() {
    let dispatch_at = "2026-11-01T00:00:01Z";
    let retire_at = "2026-11-01T00:00:03Z";
    let agent = starting_agent("2026-11-01T00:00:00Z");
    let initial = agent.conversation.first_message.clone().unwrap();
    for first in first_message_retirement_cases(initial, dispatch_at) {
        let mut current = agent.clone();
        current.conversation.last_seq = 12;
        if first.state == FirstMessageDelivery::ExecutionObserved {
            current.conversation.active_turn = first.turn_sequence;
        }
        current.conversation.first_message = Some(first.clone());
        let (retired, logs) = terminal_agent(&current, retire_at).unwrap();
        let result = retired.conversation.first_message.as_ref().unwrap();
        let mut evidence = result.clone();
        evidence.state = first.state;
        evidence.failed_at.clone_from(&first.failed_at);
        evidence.failure.clone_from(&first.failure);
        assert_eq!(evidence, first);
        assert_eq!(result.state, FirstMessageDelivery::Failed);
        assert_eq!(result.failed_at.as_deref(), Some(retire_at));
        assert!(!result.failure.as_ref().unwrap().retryable);
        result.validate().unwrap();
        assert!(logs.iter().any(|entry| matches!(
            entry.kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation,
            } if recovery_generation == first.recovery_generation
        )));
        assert_eq!(logs.first().unwrap().seq, 13);
        assert_eq!(retired.conversation.last_seq, logs.last().unwrap().seq);
        assert!(retired.conversation.active_turn.is_none());
    }
}
