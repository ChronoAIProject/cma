use super::*;
use layer2_core::sandbox::store::{
    SandboxReconciliationStore as _, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
    WorkspaceAdmissionStore,
};

mod paused_stop;
mod public_api;
mod stopped_worktree;

async fn completed_retirement(
    harness: &Harness<impl FixtureStore>,
    remove_runtime: bool,
    released_home: bool,
) {
    let mut parent = harness
        .store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = parent.revision;
    let stamp = rfc3339_at(harness.now + Duration::from_secs(10));
    if remove_runtime {
        harness.adapter.teardown(&harness.runtime).await.unwrap();
    }
    if parent.status != SandboxStatus::Retiring {
        parent.begin_retirement(stamp.clone()).unwrap();
        harness
            .store
            .save_sandbox(expected, parent.clone())
            .await
            .unwrap();
    }
    let expected = parent.revision;
    parent.runtime = None;
    if released_home {
        let mut home = layer2_core::sandbox::SandboxHome::reserve(
            &parent.id,
            layer3_adapter::HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture".into(),
                capacity_gib: 64,
                template_name: "fixture-seed".into(),
                template_generation: "generation-one".into(),
            },
        )
        .unwrap();
        home.released = true;
        parent.lifecycle.home = Some(Box::new(home));
    }
    parent.credential.delivered = false;
    parent.credential.current = None;
    parent
        .transition(SandboxStatus::Retired, stamp.clone(), None)
        .unwrap();
    parent
        .work
        .schedule(layer2_core::sandbox::SandboxWorkStep::WaitForPurge, stamp);
    assert_eq!(parent.validate(), Ok(()));
    harness.store.save_sandbox(expected, parent).await.unwrap();
}

#[tokio::test]
async fn retired_sandbox_deletes_an_agent_stopped_during_first_worktree_creation() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let origin = AgentOrigin::Lifecycle {
        operation_id: "interrupted-startup".into(),
    };
    let creation_key = format!(
        "lifecycle:{}",
        layer2_core::profiles::content_digest(&origin).unwrap()
    );
    let admission = harness
        .store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: harness.workspace.owner.clone(),
            workspace_id: harness.workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: agent_profile(Vec::new()),
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            title: None,
            first_message: None,
            origin,
            creation_key,
            event_at: rfc3339_at(harness.now),
        })
        .await
        .unwrap();
    let admitted = &admission.creation().agent;
    let mut parent = harness
        .store
        .get_sandbox(&admitted.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let at = harness.now + Duration::from_secs(5);
    let expected = parent.revision;
    parent.begin_retirement(rfc3339_at(at)).unwrap();
    harness
        .store
        .save_sandbox(expected, parent.clone())
        .await
        .unwrap();
    let outcome = harness
        .store
        .recover_runtime_loss(SandboxRuntimeLossRequest {
            sandbox_id: parent.id.clone(),
            expected_revision: parent.revision,
            expected_runtime: parent.runtime.clone(),
            retain_runtime: false,
            native_retirement_finality: false,
            interruption_cause: layer2_core::sandbox::SandboxInterruptionCause::OutOfMemory,
            observed_at: rfc3339_at(at),
        })
        .await
        .unwrap();
    assert_eq!(outcome, SandboxRuntimeLossOutcome::RecoveryScheduled);
    let stopped = harness.stored(&admitted.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    let tree = harness
        .store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Creating);
    completed_retirement(&harness, false, true).await;
    let before = harness.backend.requests().await.len();
    let at = harness.now + Duration::from_secs(11);
    assert!(stopped.has_no_runtime_effects());
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: rfc3339_at(at),
        })
        .await
        .unwrap();
    assert!(harness.worker.run_one(&stopped.id, at).await.unwrap());
    let pending = harness.stored(&stopped.id).await;
    assert_eq!(pending.status, AgentStatus::Stopped);
    assert_eq!(pending.work.step, AgentWorkStep::EnsureProcessClosed);
    assert_eq!(pending.work.attempts, 1);
    assert_eq!(
        harness.store.get_worktree(&tree.id).await.unwrap(),
        Some(tree)
    );
    assert_eq!(harness.backend.requests().await.len(), before);

    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let before = harness.backend.requests().await.len();
    let at = at + Duration::from_secs(60);
    for _ in 0..4 {
        harness.worker.run_one(&stopped.id, at).await.unwrap();
    }
    let agent = harness.stored(&admitted.id).await;
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.status, AgentStatus::Deleted);
    assert_eq!(agent.work.receipts, stopped.work.receipts);
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    assert_eq!(harness.backend.requests().await.len(), before);
}

#[tokio::test]
async fn retired_sandbox_agent_delete_removes_records_without_recreating_runtime_or_fabricating_receipts(
) {
    for (remove_runtime, retained_turn) in [(true, false), (true, true), (false, true)] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let admitted = harness.admit("retired-delete", Vec::new()).await;
        let ready = harness.drive_ready(&admitted.id).await;
        harness
            .store
            .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
                target: AgentControlTarget::from(&ready),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(harness.now + Duration::from_secs(5)),
            })
            .await
            .unwrap();
        for _ in 0..3 {
            assert!(harness
                .worker
                .run_one(&ready.id, harness.now + Duration::from_secs(5))
                .await
                .unwrap());
        }
        let mut stopped = harness.stored(&ready.id).await;
        assert_eq!(stopped.status, AgentStatus::Stopped);
        if retained_turn {
            let revision = stopped.revision;
            stopped.conversation.active_turn = Some(9);
            stopped.revision += 1;
            harness
                .store
                .save_agent(revision, stopped.clone())
                .await
                .unwrap();
        }
        completed_retirement(&harness, remove_runtime, false).await;
        let before = harness.backend.requests().await.len();
        harness
            .store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&stopped),
                requested_at: rfc3339_at(harness.now + Duration::from_secs(11)),
            })
            .await
            .unwrap();
        for _ in 0..4 {
            harness
                .worker
                .run_one(&ready.id, harness.now + Duration::from_secs(11))
                .await
                .unwrap();
        }
        let deleted = harness.stored(&ready.id).await;
        assert_eq!(
            deleted.status,
            if remove_runtime {
                AgentStatus::Deleted
            } else {
                AgentStatus::Stopped
            }
        );
        assert_eq!(deleted.work.receipts, stopped.work.receipts);
        assert_eq!(
            deleted.conversation.active_turn,
            stopped.conversation.active_turn
        );
        assert_eq!(
            deleted.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        assert_eq!(harness.backend.requests().await.len(), before);
        let worktree = harness
            .store
            .get_worktree(&ready.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            worktree.status,
            if remove_runtime {
                WorktreeStatus::Removed
            } else {
                WorktreeStatus::Ready
            }
        );
    }
}

#[tokio::test]
async fn retired_home_settles_failed_worktree_debt_only_after_observing_runtime_absence() {
    use layer2_core::sandbox::AgentCleanupDebt;
    use layer3_adapter::WorktreeRequest;

    for (remove_runtime, released_home, wrong_evidence) in [
        (true, true, None),
        (false, true, None),
        (true, false, None),
        (true, true, Some("operation")),
        (true, true, Some("digest")),
    ] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let mut failed = harness.admit("retired-first-worktree", Vec::new()).await;
        let mut worktree = harness
            .store
            .get_worktree(&failed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let request = WorktreeRequest::new(
            format!(
                "worktree:{}:{}:add:v1",
                harness.workspace.name, worktree.name
            ),
            harness.workspace.name.clone(),
            worktree.name.clone(),
            worktree.base_commit.clone(),
        );
        // Model an old Failed row whose Worktree mutation had an uncertain result.
        let agent_revision = failed.revision;
        failed
            .transition(AgentStatus::Failed, rfc3339_at(harness.now), None)
            .unwrap();
        failed.work.step = AgentWorkStep::None;
        failed.work.cleanup_debt.push(AgentCleanupDebt {
            step: AgentWorkStep::AddWorktree,
            operation_id: request.operation_id,
            request_sha256: request.request_sha256,
        });
        if let Some(field) = wrong_evidence {
            let debt = &mut failed.work.cleanup_debt[0];
            match field {
                "operation" => debt.operation_id = "worktree:project:wt-2:add:v1".into(),
                "digest" => debt.request_sha256 = "b".repeat(64),
                _ => unreachable!(),
            }
        }
        let worktree_revision = worktree.revision;
        worktree.transition(WorktreeStatus::Failed).unwrap();
        harness
            .store
            .save_worktree(worktree_revision, worktree)
            .await
            .unwrap();
        harness
            .store
            .save_agent(agent_revision, failed.clone())
            .await
            .unwrap();
        completed_retirement(&harness, remove_runtime, released_home).await;
        let before = harness.backend.requests().await.len();
        let at = harness.now + Duration::from_secs(11);
        harness
            .store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&failed),
                requested_at: rfc3339_at(at),
            })
            .await
            .unwrap();
        for _ in 0..4 {
            harness.worker.run_one(&failed.id, at).await.unwrap();
        }
        let agent = harness.stored(&failed.id).await;
        let worktree = harness
            .store
            .get_worktree(&failed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        if remove_runtime && released_home && wrong_evidence.is_none() {
            assert_eq!(agent.status, AgentStatus::Deleted);
            assert_eq!(worktree.status, WorktreeStatus::Removed);
            assert!(agent.work.cleanup_debt.is_empty());
        } else {
            assert_eq!(agent.status, AgentStatus::Failed);
            assert_eq!(worktree.status, WorktreeStatus::Failed);
            assert_eq!(agent.work.cleanup_debt, failed.work.cleanup_debt);
        }
        assert_eq!(agent.work.receipts, failed.work.receipts);
        assert_eq!(harness.backend.requests().await.len(), before);
    }
}

#[tokio::test]
async fn retired_sandbox_workspace_removal_requires_provider_absence_and_finishes_pending_work() {
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    for remove_runtime in [true, false] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        completed_retirement(&harness, remove_runtime, false).await;
        harness
            .store
            .begin_workspace_removal(
                &harness.workspace.id,
                &harness.workspace.owner,
                rfc3339_at(harness.now + Duration::from_secs(11)),
            )
            .await
            .unwrap();
        let before = harness.backend.requests().await.len();
        let worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: harness.store.clone(),
                adapter: harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("retired-cleanup", DEPLOYMENT_ID),
        );
        worker
            .run_one(&harness.workspace.id, harness.now + Duration::from_secs(11))
            .await
            .unwrap();
        let workspace = harness
            .store
            .get_workspace(&harness.workspace.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            workspace.status,
            if remove_runtime {
                WorkspaceStatus::Removed
            } else {
                WorkspaceStatus::Removing
            }
        );
        assert_eq!(harness.backend.requests().await.len(), before);
    }
}
