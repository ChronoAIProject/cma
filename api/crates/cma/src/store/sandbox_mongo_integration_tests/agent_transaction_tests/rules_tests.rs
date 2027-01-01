use super::*;
use cma_core_store::conversation_mutation_validation::validate_mutation;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentPreparationStage;

#[test]
fn agent_log_terminal_capacity_requires_a_terminal_publication() {
    let mut starting = agent_for_worker("agt_log_capacity", NOW);
    let started_at =
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "start-log-capacity-agent".into(),
        MajorOpKind::StartAgent,
        "worker".into(),
        started_at,
    )
    .unwrap();
    starting.hydrate_operation_lease(Some(lease.clone()));
    let publication =
        |current: &Agent,
         agent: Agent,
         appended_at: &str,
         agent_logs: Vec<AgentLogKind>,
         sandbox_event: Option<SandboxEventKind>| AgentWorkMutation {
            expected_agent_revision: current.revision,
            holder: current.operation_lease().unwrap().owner_member.clone(),
            fence: current.operation_lease().unwrap().op_fence,
            agent,
            worktree: None,
            appended_at: appended_at.into(),
            sandbox_event,
            agent_logs,
        };

    let mut ready = starting.clone();
    ready.status = AgentStatus::Ready;
    let ready = publication(&starting, ready, NOW, vec![], None);
    assert_eq!(
        publication_capacity(&starting, &ready),
        AppendCapacity::Normal
    );

    let failure = TypedFailure {
        class: "startup_failed".into(),
        detail: "runtime did not start".into(),
    };
    let mut failed = starting.clone();
    failed.status = AgentStatus::Failed;
    failed.work.settle(MINUTE.into());
    failed.updated_at = MINUTE.into();
    failed.failure = Some(failure.clone());
    let failed = publication(
        &starting,
        failed,
        MINUTE,
        vec![AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::AddWorktree,
            failure: failure.clone(),
        }],
        Some(SandboxEventKind::AgentStatusChanged {
            agent_id: starting.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }),
    );
    assert_eq!(
        publication_capacity(&starting, &failed),
        AppendCapacity::StopOrFailure
    );
    let mut incomplete_failure = failed.clone();
    incomplete_failure.agent_logs.clear();
    assert_eq!(
        publication_capacity(&starting, &incomplete_failure),
        AppendCapacity::Normal
    );

    let mut stopping = starting.clone();
    stopping
        .request_stop(AgentStopReason::Owner, NOW.into())
        .unwrap();
    let stop_lease = ActiveOpLease::successor(
        Some(&lease),
        "stop-log-capacity-agent".into(),
        MajorOpKind::StopAgent,
        "worker".into(),
        started_at,
    )
    .unwrap();
    stopping.hydrate_operation_lease(Some(stop_lease.clone()));

    let mut stopped = stopping.clone();
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    stopped.work.settle(MINUTE.into());
    stopped.hydrate_operation_lease(None);
    let stopped = publication(
        &stopping,
        stopped,
        MINUTE,
        vec![AgentLogKind::Stopped {
            reason: AgentStopReason::Owner.as_str().into(),
        }],
        Some(SandboxEventKind::AgentStatusChanged {
            agent_id: stopping.id.clone(),
            from: AgentStatus::Stopping,
            to: AgentStatus::Stopped,
        }),
    );
    assert_eq!(
        publication_capacity(&stopping, &stopped),
        AppendCapacity::StopOrFailure
    );
    assert_eq!(
        publication_capacity(&starting, &stopped),
        AppendCapacity::Normal
    );
    let mut wrong_stop_fence = stopped.clone();
    wrong_stop_fence.fence = lease.op_fence;
    assert_eq!(
        publication_capacity(&stopping, &wrong_stop_fence),
        AppendCapacity::Normal
    );
    let mut wrong_stop = stopped.clone();
    wrong_stop.agent_logs = vec![AgentLogKind::Stopped {
        reason: AgentStopReason::Operator.as_str().into(),
    }];
    assert_eq!(
        publication_capacity(&stopping, &wrong_stop),
        AppendCapacity::Normal
    );

    let mut deleting = stopped.agent.clone();
    deleting.request_delete(MINUTE.into()).unwrap();
    let delete_lease = ActiveOpLease::successor(
        Some(&stop_lease),
        "delete-log-capacity-agent".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        started_at + 60_000,
    )
    .unwrap();
    deleting.hydrate_operation_lease(Some(delete_lease));
    let mut deleted = deleting.clone();
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    deleted.work.settle(TWO_MINUTES.into());
    deleted.hydrate_operation_lease(None);
    let deleted = publication(
        &deleting,
        deleted,
        TWO_MINUTES,
        vec![AgentLogKind::Deleted],
        Some(SandboxEventKind::AgentDeleted {
            agent_id: starting.id.clone(),
        }),
    );
    assert_eq!(
        publication_capacity(&deleting, &deleted),
        AppendCapacity::Delete
    );
    assert_eq!(
        publication_capacity(&stopped.agent, &deleted),
        AppendCapacity::Normal
    );
    let mut wrong_delete_fence = deleted.clone();
    wrong_delete_fence.fence = stop_lease.op_fence;
    assert_eq!(
        publication_capacity(&deleting, &wrong_delete_fence),
        AppendCapacity::Normal
    );
    let mut duplicate_delete = deleted.clone();
    duplicate_delete.agent_logs.push(AgentLogKind::Deleted);
    assert_eq!(
        publication_capacity(&deleting, &duplicate_delete),
        AppendCapacity::Normal
    );
    assert_eq!(
        publication_capacity(&starting, &deleted),
        AppendCapacity::Normal
    );
}

#[test]
fn mongo_agent_conversation_validation_fences_every_durable_boundary() {
    let current = conversation_agent_for_rules("agt_conversation_rules");
    let mutation = begin_conversation_turn(current.clone());
    assert!(validate_mutation(&current, 2, &mutation).is_ok());

    let rejected = |mutation: &AgentConversationMutation, actual_last_seq| {
        assert_eq!(
            validate_mutation(&current, actual_last_seq, mutation),
            Err(SandboxStoreError::Conflict)
        );
    };
    let mut invalid = mutation.clone();
    invalid.appended_at = "not-a-timestamp".into();
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.runtime_generation = 0;
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.expected_agent_revision += 1;
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.expected_last_seq += 1;
    rejected(&invalid, 2);
    rejected(&mutation, 1);
    let mut invalid = mutation.clone();
    invalid.agent.conversation.last_seq += 1;
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.agent.conversation.conversation_id = Some("different-conversation".into());
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.agent.conversation.runtime_generation = Some(2);
    rejected(&invalid, 2);
    let mut invalid = mutation.clone();
    invalid.agent.requested_stop_reason = Some(AgentStopReason::Owner);
    rejected(&invalid, 2);
    let mut invalid = mutation;
    invalid.agent_logs.clear();
    rejected(&invalid, 2);
}
