use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::paused_stop::{
    park_parent, publish_retirement, release_original_home, seal_retirement, stop_lease,
    stop_request,
};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::native_retire::RetirementPublication;
use crate::store::skill_result_test_support;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentControlResult, AgentLogPublicationIdentity};
use layer2_core::sandbox::AgentCleanupDebt;
use layer3_adapter::WorktreeRequest;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_stopped_first_worktree_after_retirement() {
    for record_intent in [true, false] {
        let fixture = ScopedDeleteFixture::new().await;
        let stopped = stop_during_first_worktree(&fixture, record_intent).await;
        remove_after_retirement(&fixture, &stopped).await;
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_stopped_first_worktree_in_both_log_formats() {
    for segmented in [false, true] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let stopped = stop_during_first_worktree(&fixture, true).await;
        if segmented {
            skill_result_test_support::enable_segments(&harness.store, &stopped).await;
            harness
                .store
                .append_agent_log_keyed(
                    &stopped.id,
                    &AgentLogPublicationIdentity {
                        key: "stopped-worktree-adoption".into(),
                        fingerprint: [7; 32],
                        appended_at: layer2_core::now_rfc3339(),
                    },
                    AgentLogKind::AvailableCommandsSet {
                        commands: Vec::new(),
                    },
                )
                .await
                .unwrap();
        }
        skill_result_test_support::assert_format(&harness.store, &stopped.id, segmented).await;
        let stopped = harness.stored(&stopped.id).await;
        remove_after_retirement(&fixture, &stopped).await;
        fixture.database.drop().await.unwrap();
    }
}

async fn stop_during_first_worktree(fixture: &ScopedDeleteFixture, record_intent: bool) -> Agent {
    let harness = &fixture.harness;
    let mut starting = harness.admit("interrupted-worktree", Vec::new()).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    let startup = fixture.lease(&starting.id).await;
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    let tree = harness
        .store
        .get_worktree(&starting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Creating);
    if record_intent {
        // Restore the exact historical debt from before Open prepared both
        // resources atomically. The new store still carries this debt for retirement.
        let request = WorktreeRequest::new(
            format!("worktree:{}:{}:add:v1", harness.workspace.name, tree.name),
            harness.workspace.name.clone(),
            tree.name.clone(),
            tree.base_commit,
        );
        let revision = starting.revision;
        starting.work.cleanup_debt.push(AgentCleanupDebt::worktree(
            request.operation_id,
            request.request_sha256,
        ));
        starting.revision += 1;
        let authority = fixture
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: starting.id.clone(),
                sandbox_id: starting.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        authority
            .run(harness.store.save_agent(revision, starting.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(harness.stored(&starting.id).await, starting);
    }
    let stopping = harness
        .store
        .schedule_agent_stop(stop_request(&starting, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    assert!(stop_lease(&stopping).op_fence > startup.op_fence);
    assert_eq!(stopping.work.cleanup_debt, starting.work.cleanup_debt);
    let candidate = fixture.candidate(&starting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&starting.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert!(stopped.operation_lease().is_none());
    assert_eq!(stopped.work.cleanup_debt, starting.work.cleanup_debt);
    assert!(stopped.conversation.conversation_id.is_none());
    let tree = harness
        .store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.agent_id.as_ref(), Some(&stopped.id));
    assert!(matches!(
        tree.status,
        WorktreeStatus::Creating | WorktreeStatus::Failed
    ));
    stopped
}

async fn remove_after_retirement(fixture: &ScopedDeleteFixture, stopped: &Agent) {
    let harness = &fixture.harness;
    park_parent(harness, stopped, false).await;
    let original_log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    let before = harness.backend.requests().await;
    let seal = seal_retirement(&harness.store, stopped).await;

    let deleted = harness.stored(&stopped.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.original_open, stopped.work.original_open);
    assert_eq!(deleted.stop_reason, stopped.stop_reason);
    assert_eq!(deleted.stopped_at, stopped.stopped_at);
    assert_eq!(
        harness
            .store
            .get_worktree(&stopped.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(
        harness
            .store
            .get_workspace(&harness.workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    let log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    assert!(log.starts_with(&original_log));
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );

    for unavailable in [false, true] {
        harness.backend.set_inventory_unavailable(unavailable);
        let inventory = harness.adapter.runtime_inventory().await;
        if unavailable {
            assert!(inventory.is_err());
        } else {
            assert!(inventory
                .unwrap()
                .iter()
                .any(|runtime| runtime.sandbox_id == stopped.sandbox_id.as_str()));
        }
        assert_eq!(
            publish_retirement(&harness.store, &seal).await,
            RetirementPublication::Pending
        );
        assert!(matches!(
            harness.store.schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&deleted),
                requested_at: layer2_core::now_rfc3339(),
            }).await.unwrap(),
            AgentControlResult::Existing(replayed) if replayed == deleted
        ));
        assert_eq!(
            harness.store.agent_log(&stopped.id, 0, 100).await.unwrap(),
            log
        );
        assert_eq!(harness.backend.requests().await, before);
    }
    harness.backend.set_inventory_unavailable(false);
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let after_teardown = harness.backend.requests().await;
    release_original_home(harness, &seal).await;
    assert!(matches!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Retired { .. }
    ));
    let parent = harness
        .store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retired);
    assert!(parent.lifecycle.home.is_none_or(|home| home.released));
    assert_eq!(harness.backend.requests().await, after_teardown);
    assert_eq!(
        harness.store.agent_log(&stopped.id, 0, 100).await.unwrap(),
        log
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_without_open_settles_stop_and_delete_locally() {
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStopRequest, SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
    };
    use mongodb::bson::doc;

    for (ready, reason, pinned, physical_refusal) in [
        (false, AgentStopReason::Owner, false, false),
        (true, AgentStopReason::Owner, false, false),
        (true, AgentStopReason::SandboxRetired, false, false),
        (true, AgentStopReason::Owner, true, false),
        (true, AgentStopReason::Owner, false, true),
    ] {
        let fixture = ScopedDeleteFixture::new().await;
        let h = &fixture.harness;
        h.store.install_sandbox_admission_routing_fixture().unwrap();
        let source = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        let profile =
            super::public_api::publish_bootstrap_workspace_profile(&fixture, &source.workspace)
                .await;
        let mut parent = source
            .store
            .get_sandbox(&source.workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let operation = "bootstrap-local-control";
        parent.origin = SandboxOrigin::Lifecycle {
            operation_id: operation.into(),
        };
        parent.profile.content.workspace_profiles =
            vec![layer2_core::profiles::WorkspaceProfileRef::new(
                profile.id.clone(),
                profile.revision,
            )];
        parent.profile.digest =
            layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
        let mut provisioning = parent.clone();
        provisioning.status = SandboxStatus::Provisioning;
        provisioning.runtime = None;
        provisioning.lifecycle.home = None;
        provisioning.lifecycle.runtime_generation_high_water = 0;
        provisioning.credential.current = None;
        provisioning.credential.delivered = false;
        let at = rfc3339_at(h.now);
        provisioning.work.ready_at.clone_from(&at);
        h.store
            .admit_sandbox(
                SandboxAdmission::new(
                    provisioning,
                    SandboxAdmissionName::Exact(parent.name.clone()),
                    4,
                    at.clone(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let mut workspace = source.workspace.clone();
        workspace.profile = profile;
        workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
        let mut preparing = workspace.clone();
        preparing.status = WorkspaceStatus::Preparing;
        preparing.resolved_commit = None;
        preparing.ready_at = None;
        preparing.work = WorkspaceWorkState::new(at.clone());
        h.store.create_workspace(preparing).await.unwrap();
        let origin = AgentOrigin::Lifecycle {
            operation_id: operation.into(),
        };
        let agent = h
            .store
            .admit_agent(AgentAdmission {
                binding: None,
                created_by: None,
                owner: workspace.owner.clone(),
                workspace_id: workspace.id.clone(),
                agent_id: AgentId::generate(),
                worktree_id: WorktreeId::generate(),
                profile: agent_profile(Vec::new()),
                capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                title: None,
                first_message: None,
                creation_key: format!(
                    "lifecycle:{}",
                    layer2_core::profiles::content_digest(&origin).unwrap()
                ),
                origin,
                event_at: at,
            })
            .await
            .unwrap()
            .creation()
            .agent
            .clone();
        assert!(agent.has_no_runtime_effects());
        let authority = fixture
            .coordinator
            .acquire(&agent.id)
            .await
            .unwrap()
            .unwrap();
        let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: &authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &[bucket],
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id: bucket,
            placement_revision: scope.placement_revision,
        };
        let claim = || async {
            authority
                .run(
                    h.store
                        .claim_in(&scope, &candidate, SystemTime::now(), None),
                )
                .await
                .unwrap()
                .unwrap_or_else(|error| {
                    panic!(
                        "startup claim failed: {} ({:?})",
                        error.store_error, error.detail
                    )
                })
        };
        assert!(claim().await.is_none());
        let startup = if ready {
            let current = h.store.get_sandbox(&parent.id).await.unwrap().unwrap();
            parent.revision = current.revision + 1;
            h.store
                .save_sandbox(current.revision, parent)
                .await
                .unwrap();
            let current = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
            workspace.next_worktree_number = current.next_worktree_number;
            workspace.revision = current.revision + 1;
            h.store
                .save_workspace(current.revision, workspace)
                .await
                .unwrap();
            let claimed = claim().await.expect("ready startup claim");
            assert_eq!(
                authority
                    .run(h.store.startup_custody(&claimed, None))
                    .await
                    .unwrap()
                    .unwrap(),
                Some(claimed.lease.clone())
            );
            Some(claimed)
        } else {
            None
        };
        if pinned {
            authority
                .run(super::public_api::pin_bootstrap_open(
                    &fixture,
                    startup.as_ref().unwrap(),
                ))
                .await
                .unwrap();
            assert!(h.stored(&agent.id).await.has_no_runtime_effects());
            let row = fixture.row(&agent.id).await;
            assert!(!row.contains_key("startup_ready_receipt"));
            assert!(row.contains_key("startup_open_payload"));
            assert!(row.contains_key("startup_open_provenance"));
        }
        h.backend.record_receiver_observations();
        let before = h.backend.requests().await.len();
        let current = h.stored(&agent.id).await;
        h.store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&current),
                reason: reason.clone(),
                requested_at: layer2_core::now_rfc3339(),
            })
            .await
            .unwrap();
        if let Some(claimed) = &startup {
            assert!(authority
                .run(h.store.startup_custody(claimed, None))
                .await
                .unwrap()
                .unwrap()
                .is_none());
        }
        assert!(claim().await.is_none());
        if pinned {
            authority
                .run(super::public_api::finish_pinned_bootstrap_controls(
                    &fixture, &source, &scope, &candidate,
                ))
                .await
                .unwrap();
            fixture.database.drop().await.unwrap();
            continue;
        }
        if physical_refusal {
            authority
                .run(super::assert_preparing_physical_stop_refused(
                    &fixture, &source, &scope, &candidate,
                ))
                .await
                .unwrap();
        }
        let candidate = fixture.candidate(&agent.id).await;
        fixture.run(&candidate).await;
        let stopped = h.stored(&agent.id).await;
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(reason));
        assert!(stopped.has_no_runtime_effects() && stopped.work.is_settled());
        assert!(stopped.operation_fence() > current.operation_fence());
        assert_eq!(
            fixture
                .row(&agent.id)
                .await
                .get_document("agent_stop_finality")
                .unwrap(),
            &doc! {"kind": "undispatched"}
        );
        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        };
        h.store
            .schedule_agent_delete(request.clone())
            .await
            .unwrap();
        let candidate = fixture.candidate(&agent.id).await;
        fixture.run(&candidate).await;
        let deleted = h.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.has_no_runtime_effects() && deleted.work.is_settled());
        assert_eq!(
            h.store
                .get_worktree(&agent.worktree_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorktreeStatus::Removed
        );
        fixture
            .assert_deleted_replay_and_history(request, &stopped, &deleted)
            .await;
        let logs = h.store.agent_log(&agent.id, 0, 32).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
                .count(),
            1
        );
        assert_eq!(h.backend.requests().await.len(), before);
        assert!(h.backend.open_agent_complete_observations().is_empty());
        fixture.database.drop().await.unwrap();
    }
}
