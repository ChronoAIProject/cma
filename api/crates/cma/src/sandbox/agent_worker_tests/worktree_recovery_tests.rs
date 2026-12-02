use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::connection_recovery_cases::settled_agent_fence;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use super::*;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::{Authorization, Caller, Capability};
use layer3_adapter::hosted::HostedMutation;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worktree_recovery_keeps_original_failure_and_completes_same_agent_startup() {
    let (fixture, receiver) = scoped_receiver().await;
    let harness = &fixture.harness;
    let original = harness.admit("worktree-recovery", vec![]).await;
    let operation = fixture.lease(&original.id).await;
    assert_eq!(operation.op_kind, MajorOpKind::StartAgent);
    receiver.refuse(
        ReceiverEffect::Open,
        AdapterError::Rejected(
            "agent_worktree_checkout_retained: worktree addition left partial or mismatched Git state; explicit recovery is required"
                .into(),
        ),
    );
    fixture.run(&fixture.candidate(&original.id).await).await;
    let failed = harness.stored(&original.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_runtime_rejected"
    );
    assert_eq!(failed.work.resolved_skills, Some(vec![]));
    let original_worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = harness
        .store
        .get_workspace(&failed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let debt = layer2_core::sandbox::worktree_add_cleanup_debt(&workspace, &original_worktree);
    assert_eq!(failed.work.cleanup_debt, [debt.clone()]);
    let old_logs = harness.store.agent_log(&failed.id, 0, 100).await.unwrap();
    let owner = Caller::new(
        failed.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let next = harness
        .store
        .begin_agent_worktree_recovery(
            &failed.id,
            &owner,
            "awr_explicit",
            &WorktreeId::generate(),
            rfc3339_at(harness.now),
        )
        .await
        .unwrap();
    assert_eq!(next.id, original.id);
    assert_ne!(next.worktree_id, original.worktree_id);
    assert_eq!(
        next.work.worktree_recoveries[0].original_worktree,
        original_worktree
    );
    assert_eq!(
        next.work.worktree_recoveries[0].original_failure,
        *failed.failure.as_ref().unwrap()
    );
    let archived = &next.work.worktree_recoveries[0].original_cleanup_debt;
    assert_eq!(archived.operation_id, debt.operation_id);
    assert_eq!(archived.request_sha256, debt.request_sha256);
    assert_eq!(next.work.resolved_skills, failed.work.resolved_skills);
    let recovery = fixture.lease(&original.id).await;
    assert_eq!(recovery.op_kind, MajorOpKind::StartAgent);
    assert_eq!(recovery.phase, OpExecPhase::Executing);
    assert_ne!(recovery.op_id, operation.op_id);
    assert!(recovery.op_fence > operation.op_fence);
    fixture.run(&fixture.candidate(&original.id).await).await;
    let ready = harness.stored(&original.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.conversation.conversation_id.is_some());
    assert_eq!(
        ready.work.worktree_recoveries,
        next.work.worktree_recoveries
    );
    let retained = harness
        .store
        .get_worktree(&original.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, WorktreeStatus::Failed);
    assert_eq!(retained.path, original_worktree.path);
    assert_eq!(retained.branch, original_worktree.branch);
    let logs = harness.store.agent_log(&ready.id, 0, 100).await.unwrap();
    assert_eq!(&logs[..old_logs.len()], &old_logs);
    let requests = receiver.mutations();
    let additions = requests
        .iter()
        .filter_map(|request| match request {
            HostedMutation::OpenComplete(value) => {
                Some(value.request.resources.worktree.name.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(additions, ["wt-1", "wt-2"]);
    assert!(!requests
        .iter()
        .any(|request| matches!(request, HostedMutation::PurgeSlot(_))));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn published_agent_stop_does_not_wait_for_old_connection_lease_and_fences_old_publication() {
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::store::AgentStopRequest;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("stop-published-lease", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    fixture.run(&candidate).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let original_fence = settled_agent_fence(&fixture, &agent.id).await;
    let owner = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let witness = harness
        .store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .expect("Ready attachment witness before Stop");
    assert_eq!(witness.attachment.authority_fence, original_fence);

    let stopping = harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::BindingRetired,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(stopping.status, AgentStatus::Stopping);
    assert!(stopping.work.cleanup_not_before.is_none());
    let stop = fixture.lease(&agent.id).await;
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    assert!(stop.op_fence > original_fence);
    assert!(harness
        .store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .is_none());

    fixture.run(&candidate).await;
    let terminal = harness.stored(&agent.id).await;
    assert_eq!(terminal.status, AgentStatus::Stopped);
    assert_eq!(terminal.stop_reason, Some(AgentStopReason::BindingRetired));
    assert_eq!(
        terminal.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(terminal.worktree_id, ready.worktree_id);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .homes
        .contains_key(&AgentSlot::new(agent.id.to_string())));
    fixture.database.drop().await.unwrap();
}
