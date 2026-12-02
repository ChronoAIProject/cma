use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_maintenance::mongo_integration_tests::{database, ready_agent};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope,
    SandboxLifecycleMutation, SandboxMutationGuard, SandboxReconciliationStore, SandboxStore,
    WorktreeStore,
};
use layer2_core::sandbox::{
    AgentLogKind, AgentStatus, RuntimeBinding, SandboxEventKind, SandboxStatus, Worktree,
    WorktreeStatus,
};
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle, RuntimeStatus};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_runtime_loss_publishes_discoverable_revive_authority() {
    for (child_count, segmented) in [(0, false), (2, false), (3, true)] {
        let (client, name, store) = database().await;
        let active = MongoSandboxStore::retained_pause_fixture_sandbox();
        store.create_sandbox(active.clone()).await.unwrap();
        let mut children = Vec::new();
        for index in 0..child_count {
            let mut agent = ready_agent(&active, &format!("agt-retained-loss-{index}"));
            store
                .insert_retained_history_fixture(&mut agent, &active.updated_at)
                .await;
            if segmented && index == 1 {
                store.install_segmented_control_fixture(&agent).await;
            }
            if index == 0 {
                // An already settled numbered predecessor must retain its fence.
                let update = store
                    .agents
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$set": {"op_lease": {"op_fence": 7_i64}}},
                    )
                    .await
                    .unwrap();
                assert_eq!(update.matched_count, 1);
                agent.hydrate_operation_fence(7);
            }
            store
                .create_worktree(Worktree {
                    id: agent.worktree_id.clone(),
                    workspace_id: agent.workspace_id.clone(),
                    sandbox_id: active.id.clone(),
                    owner: active.owner.clone(),
                    name: format!("wt-{index}"),
                    path: format!("/home/cma/recovery/.worktrees/wt-{index}"),
                    branch: format!("cma/wt-{index}"),
                    base_commit: "a".repeat(40),
                    status: WorktreeStatus::Ready,
                    agent_id: Some(agent.id.clone()),
                    revision: 1,
                })
                .await
                .unwrap();
            assert_eq!(
                store.get_agent(&agent.id).await.unwrap(),
                Some(agent.clone())
            );
            children.push(agent);
        }
        let source = active.runtime.as_ref().unwrap();
        let request = SandboxRuntimeLossRequest {
            sandbox_id: active.id.clone(),
            expected_revision: active.revision,
            expected_runtime: active.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: layer2_core::now_rfc3339(),
        };
        // A real transaction receipt must prove the children in a fresh snapshot,
        // including their initial numbered fence and the segmented publication.
        let mut session = client.start_session().await.unwrap();
        let receipt = match super::super::apply_attempt(&store, &request, None, &mut session)
            .await
            .unwrap()
        {
            RecoveryApplication::Persist(receipt) => receipt,
            RecoveryApplication::Complete(_) => panic!("runtime loss was not staged"),
        };
        assert_eq!(
            receipt.outcome,
            SandboxRuntimeLossOutcome::RecoveryScheduled
        );
        assert!(matches!(
            crate::store::sandbox_mongo::commit_transaction(&mut session).await,
            crate::store::sandbox_mongo::CommitOutcome::Committed
        ));
        let snapshot = session.operation_time().unwrap();
        assert!(
            super::super::reconciliation::reconcile(&store, &receipt, snapshot)
                .await
                .unwrap()
        );
        assert_eq!(
            store.recover_runtime_loss(request).await.unwrap(),
            SandboxRuntimeLossOutcome::Superseded
        );
        let recovered = store.get_sandbox(&active.id).await.unwrap().unwrap();
        let ctx = store
            .read_admitted_sandbox_operation(
                &active.id,
                layer2_core::sandbox_shard_id(active.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(Some(&ctx.lease), recovered.in_flight_operation());
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(
            ctx.runtime_generation,
            source.provision_generation.unwrap() + if children.is_empty() { 1 } else { 2 }
        );
        assert_eq!(
            ctx.runtime_generation,
            recovered.lifecycle.runtime_generation_high_water
        );
        assert_eq!(ctx.owner_epoch, 1);
        assert_eq!(ctx.attempt, 0);
        assert_eq!(
            store.read_revive_unlaunched_source(&ctx).await.unwrap(),
            Some(recovered.clone())
        );
        let inputs = store
            .read_retained_revive_inputs(&ctx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(inputs.sandbox, recovered);
        assert_eq!(inputs.lease, ctx.lease);
        assert_eq!(inputs.sandbox.retained_runtime_binding(), Some(source));
        assert_eq!(inputs.sandbox.lifecycle.home, active.lifecycle.home);
        assert_eq!(
            inputs.sandbox.lifecycle.checkpoints,
            active.lifecycle.checkpoints
        );
        assert_eq!(inputs.slots.len(), children.len());
        for (index, (agent, worktree)) in inputs.slots.iter().enumerate() {
            assert_eq!(agent.id, children[index].id);
            assert_eq!(agent.status, AgentStatus::Paused);
            assert_eq!(worktree.id, children[index].worktree_id);
            assert_eq!(
                agent.conversation.conversation_id,
                children[index].conversation.conversation_id
            );
            assert!(agent.conversation.runtime_generation.unwrap() < ctx.runtime_generation);
            if index == 0 {
                assert_eq!(agent.operation_fence(), 7);
                assert!(agent.operation_lease().is_none());
            } else {
                assert_eq!(agent.operation_fence(), 1);
                let duration =
                    i64::try_from(ctx.lease.op_kind.hard_deadline().as_millis()).unwrap();
                let expected = ActiveOpLease::successor(
                    None,
                    ctx.lease.op_id.clone(),
                    ctx.lease.op_kind,
                    ctx.lease.owner_member.clone(),
                    ctx.lease.deadline_at_ms - duration,
                )
                .unwrap();
                assert_eq!(agent.operation_lease(), Some(&expected));
            }
        }
        if children.is_empty() {
            assert!(inputs.slots.is_empty());
        } else {
            publish_reopened(&store, &ctx, &recovered, &receipt.agents).await;
        }
        client.database(&name).drop().await.unwrap();
    }
}

async fn publish_reopened(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    recovered: &Sandbox,
    paused: &[Agent],
) {
    let source = recovered.retained_runtime_binding().unwrap();
    let runtime = RuntimeHandle::new(source.runtime_id.clone());
    let observed: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": recovered.id.as_str(),
        "generation": ctx.runtime_generation,
        "home_identity": recovered.retained_home_recovery().unwrap().home_identity,
        "boot_id": "b".repeat(32),
        "installation_ready": true, "credential_ready": true, "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let dispatch = "a".repeat(64);
    let receipt = "b".repeat(64);
    assert_eq!(
        store
            .confirm_revive_batch_dispatch(ctx, recovered, &runtime, &observed, &dispatch, &[])
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let at = layer2_core::now_rfc3339();
    let mut expected = Vec::new();
    assert_eq!(
        store
            .publish_retained_revive(ctx, &dispatch, &receipt, None, |current| {
                assert_eq!(current.agents, paused);
                assert_eq!(current.runtime, runtime);
                assert_eq!(current.receiver.boot_id, observed.boot_id);
                let mut next = current.sandbox.clone();
                next.publish_same_image_revival(
                    &current.lease,
                    RuntimeBinding {
                        runtime_id: runtime.0.clone(),
                        runtime_version: source.runtime_version.clone(),
                        provision_generation: Some(ctx.runtime_generation),
                        boot_id: Some(observed.boot_id.clone()),
                        bound_at: at.clone(),
                    },
                    at.clone(),
                )
                .unwrap();
                let mut agents = Vec::new();
                let mut attachments = Vec::new();
                let mut events = Vec::new();
                for original in &current.agents {
                    let mut child = original.clone();
                    let conversation_id = child.conversation.conversation_id.clone().unwrap();
                    child.conversation.runtime_generation = Some(ctx.runtime_generation);
                    child
                        .transition(AgentStatus::Ready, at.clone(), None)
                        .unwrap();
                    child.conversation.last_seq += 2;
                    let logs = vec![
                        AgentLogKind::ConversationOpened {
                            conversation_id: conversation_id.clone(),
                            runtime_generation: ctx.runtime_generation,
                        },
                        AgentLogKind::StatusChanged {
                            from: AgentStatus::Paused,
                            to: AgentStatus::Ready,
                        },
                    ];
                    attachments.push((
                        child.id.clone(),
                        HostedAttachmentIdentity {
                            runtime: runtime.clone(),
                            slot: AgentSlot::new(child.id.as_str()),
                            authority_fence: ctx.lease.op_fence,
                            boot_id: observed.boot_id.clone(),
                            rt_op_id: ctx.lease.op_id.clone(),
                            conversation_id: ConversationId::new(conversation_id),
                            stream_id: None,
                        },
                    ));
                    events.push(SandboxEventKind::AgentStatusChanged {
                        agent_id: child.id.clone(),
                        from: AgentStatus::Paused,
                        to: AgentStatus::Ready,
                    });
                    expected.push((child.clone(), logs.clone()));
                    agents.push(SandboxLifecycleAgentMutation {
                        expected_revision: original.revision,
                        agent: child,
                        logs,
                    });
                }
                events.push(SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Reviving,
                    to: SandboxStatus::Active,
                });
                Ok((
                    SandboxLifecycleMutation {
                        guard: SandboxMutationGuard::capture(&current.sandbox),
                        sandbox: next,
                        agents,
                        agent_scope: SandboxLifecycleAgentScope::Touched,
                        appended_at: at.clone(),
                        events,
                    },
                    Vec::new(),
                    attachments,
                ))
            })
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let final_parent = store.get_sandbox(&recovered.id).await.unwrap().unwrap();
    assert_eq!(final_parent.status, SandboxStatus::Active);
    assert!(final_parent.in_flight_operation().is_none());
    assert_eq!(
        final_parent.runtime.as_ref().unwrap().boot_id.as_ref(),
        Some(&observed.boot_id)
    );
    assert_eq!(final_parent.lifecycle.home, recovered.lifecycle.home);
    assert_eq!(
        final_parent.lifecycle.checkpoints,
        recovered.lifecycle.checkpoints
    );
    for (child, logs) in expected {
        assert_eq!(
            store.get_agent(&child.id).await.unwrap(),
            Some(child.clone())
        );
        let tail = store
            .agent_log(&child.id, child.conversation.last_seq - 2, 2)
            .await
            .unwrap();
        assert_eq!(
            tail.iter().map(|entry| &entry.kind).collect::<Vec<_>>(),
            logs.iter().collect::<Vec<_>>()
        );
        assert_eq!(
            tail.iter()
                .map(|entry| &entry.appended_at)
                .collect::<Vec<_>>(),
            vec![&at, &at]
        );
    }
}
