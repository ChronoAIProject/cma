use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_delete_commits_only_the_exact_atomic_purge_receipt() {
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer3_adapter::wire::v4::{
        MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest,
        PurgeAgentSlotResponse, RuntimeIdentity, WorktreeTarget,
    };

    let mut f = Fixture::new(100).await;
    position(&mut f, MajorOpKind::DeleteAgent, AgentEffect::CloseProcess).await;
    let agent = &f.agent;
    let authority = f.coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let lease = agent.operation_lease().unwrap();
    let sandbox = f
        .readback
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let workspace = f
        .readback
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = f
        .readback
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let operation_key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot")
        .to_string();
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let request = PurgeAgentSlotRequest::new_v4(
        lease.op_fence,
        PurgeAgentSlotPayload {
            rt_op_id: operation_key.clone(),
            slot: slot.clone(),
            worktree: Some(WorktreeTarget {
                workspace: workspace.name,
                name: worktree.name.clone(),
            }),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                home_identity: home.identity().unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
            },
            workspace_id: Some(workspace.id.to_string()),
        },
    );
    let receipt = |fence| {
        PurgeAgentSlotResponse::new(
            fence,
            PurgeAgentSlotReceipt {
                rt_op_id: operation_key.clone(),
                slot: slot.clone(),
            },
        )
    };
    let before = f.row().await;
    let events = f
        .readback
        .sandbox_events(&sandbox.id, 0, 100)
        .await
        .unwrap();
    let wrong = receipt(lease.op_fence + 1);
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        authority
            .run(
                f.scoped
                    .finish_active_agent_delete(agent, lease, &request, &wrong, &at)
            )
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(f.row().await, before);
    assert_eq!(
        f.readback.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree.clone())
    );
    assert_eq!(
        f.readback
            .sandbox_events(&sandbox.id, 0, 100)
            .await
            .unwrap(),
        events
    );

    let exact = receipt(lease.op_fence);
    assert_eq!(
        authority
            .run(
                f.scoped
                    .finish_active_agent_delete(agent, lease, &request, &exact, &at)
            )
            .await
            .unwrap()
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let saved = f.readback.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(saved.status, AgentStatus::Deleted);
    assert!(saved.operation_lease().is_none());
    assert_eq!(
        f.readback
            .get_worktree(&worktree.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed,
    );
    let row = f.row().await;
    let stored = row.get_document("agent_delete_finality").unwrap();
    assert_eq!(
        mongodb::bson::deserialize_from_document::<PurgeAgentSlotResponse>(stored.clone()).unwrap(),
        exact,
    );
    let saved_events = f
        .readback
        .sandbox_events(&sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(&saved_events[..events.len()], events.as_slice());
    let terminal: Vec<_> = saved_events[events.len()..]
        .iter()
        .map(|event| event.kind.clone())
        .collect();
    assert_eq!(
        terminal,
        [
            SandboxEventKind::WorktreeRemoved {
                workspace_id: workspace.id,
                worktree_id: worktree.id
            },
            SandboxEventKind::AgentDeleted {
                agent_id: agent.id.clone()
            },
        ]
    );
    f.cleanup().await;
}

pub(super) async fn position(f: &mut Fixture, operation: MajorOpKind, effect: AgentEffect) {
    if operation == MajorOpKind::StopAgent {
        assert_eq!(effect, AgentEffect::CloseProcess);
        assert_eq!(f.agent.status, AgentStatus::Stopping);
        return;
    }

    assert_eq!(operation, MajorOpKind::DeleteAgent);
    let mut stopped = fixture::stop_publication(&f.agent, MINUTE);
    stopped
        .agent
        .work
        .receipts
        .push(fixture::close_receipt(&f.agent, MINUTE));
    f.store.commit_agent_work(stopped.clone()).await.unwrap();
    let deleting = f
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped.agent),
            requested_at: MINUTE.into(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(deleting.id, f.agent.id);
    f.agent = f.claim(MINUTE).await;
    assert_eq!(f.agent.status, AgentStatus::Deleting);
    assert_eq!(
        f.agent.operation_lease().unwrap().op_kind,
        MajorOpKind::DeleteAgent
    );
    if effect == AgentEffect::CloseProcess {
        return;
    }

    let mut worktree = f
        .store
        .get_worktree(&f.agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree.transition(WorktreeStatus::Removing).unwrap();
    replace_worktree_fixture(&f.store, &worktree).await;
    if effect == AgentEffect::RemoveHome {
        assert!(!f
            .agent
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.effect == AgentEffect::RemoveHome));
        return;
    }

    assert_eq!(effect, AgentEffect::RemoveWorktree);
    let lease = f.agent.operation_lease().unwrap();
    f.agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::RemoveHome,
        operation_id: lease
            .effect_keys(f.agent.id.as_str())
            .supervisor_operation_key("remove_home")
            .to_string(),
        request_sha256: "b".repeat(64),
        completed_at: MINUTE.into(),
    });
    replace_agent_fixture(&f.store, &f.agent).await;
}
