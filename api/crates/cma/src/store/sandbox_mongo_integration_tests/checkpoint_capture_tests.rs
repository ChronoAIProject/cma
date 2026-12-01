use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxMutationGuard,
};

use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{
    active_sandbox, insert_agent, ready_agent,
};

mod concurrency_tests;
mod cooldown_tests;
mod identity_receipt_tests;
mod publication_tests;
mod quiet_tests;
mod renewal_tests;
mod writer_retry_tests;

use concurrency_tests::assert_generic_save_rejected;

const QUIET_AT: &str = "2026-09-04T23:58:00Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_pause_waits_for_missing_pinned_agents_in_the_same_transaction() {
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_transactions::ApplyError;

    let (client, name) = database("pause_profile_priority").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut agent = ready_agent(&parent, "agt_pause_profile_priority");
    let mut workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    workspace
        .profile
        .content
        .agent_profiles
        .push(layer2_core::profiles::AgentProfileRef {
            id: agent.profile.id.clone(),
            revision: agent.profile.revision,
        });
    agent.origin = layer2_core::sandbox::AgentOrigin::WorkspaceProfile { index: 0 };
    agent.creation_key = format!("workspace-profile:{}:0", workspace.id);
    store.create_workspace(workspace.clone()).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let request = || RetainedPause {
        operation_id: "fixture-pause-profile-priority",
        owner_member: "fixture-pause-worker",
        owner_epoch: 1,
        at: &at,
        cause: RetainedPauseCause::Manual,
        notice: None,
    };
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(matches!(
        store
            .stage_retained_pause_with_agents(scope, &parent, request())
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert!(store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    insert_agent(&store, &agent, QUIET_AT).await;
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (session, pausing, lease) = store
        .stage_retained_pause_with_agents(scope, &parent, request())
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let persisted = reopened.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(persisted, pausing);
    assert_eq!(persisted.status, SandboxStatus::Pausing);
    assert_eq!(persisted.operation_lease(), Some(&lease));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_runtime_assessment_requires_every_agent_log_to_match_its_head() {
    let (client, name) = database("retained_home_log_integrity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    for missing in [true, false] {
        let (parent, workspace, agent) = capture_fixture(&store, &format!("log_{missing}")).await;
        let before = store
            .retained_runtime_recovery_snapshot(&parent.id)
            .await
            .unwrap();
        assert_eq!(before.sandbox, parent);
        assert_eq!(before.agents, vec![agent.clone()]);
        assert_eq!(before.workspaces, vec![workspace]);
        let tail = store.agent_log_entry(&agent.id, 1).await.unwrap().unwrap();
        if missing {
            store
                .agent_log
                .delete_one(doc! { "agent_id": agent.id.as_str(), "seq": 1_i64 })
                .await
                .unwrap();
        } else {
            let entry = AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: 2,
                appended_at: NOW.into(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: 1,
                },
            };
            store
                .agent_log
                .insert_one(crate::store::agent_log::log_document(&entry).unwrap())
                .await
                .unwrap();
        }
        assert!(matches!(
            peer.retained_runtime_recovery_snapshot(&parent.id).await,
            Err(SandboxStoreError::SequenceConflict)
        ));
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert!(store
            .sandbox_events(&parent.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
        if missing {
            store
                .agent_log
                .insert_one(crate::store::agent_log::log_document(&tail).unwrap())
                .await
                .unwrap();
        } else {
            store
                .agent_log
                .delete_one(doc! {"agent_id": agent.id.as_str(), "seq": 2_i64})
                .await
                .unwrap();
        }
        let repaired = peer
            .retained_runtime_recovery_snapshot(&parent.id)
            .await
            .unwrap();
        assert_eq!(repaired, before);
    }
    client.database(&name).drop().await.unwrap();
}

async fn capture_fixture(store: &MongoSandboxStore, suffix: &str) -> (Sandbox, Workspace, Agent) {
    let mut parent = active_sandbox(&format!("sbx_capture_{suffix}"));
    parent.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, &format!("agt_capture_{suffix}"));
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    insert_agent(store, &agent, QUIET_AT).await;
    (parent, workspace, agent)
}

fn mutation(current: &Sandbox, next: Sandbox, at: &str) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at.into(),
        events: vec![SandboxEventKind::WorkStepCompleted {
            step: SandboxWorkStep::RunLifecycleOperation,
        }],
    }
}

fn begin(current: &Sandbox) -> SandboxLifecycleMutation {
    let mut next = current.clone();
    next.begin_checkpoint_capture(NOW.into()).unwrap();
    mutation(current, next, NOW)
}

async fn advance_capture(store: &MongoSandboxStore, current: &mut Sandbox, next: Sandbox) {
    store
        .commit_sandbox_lifecycle(mutation(current, next.clone(), NOW))
        .await
        .unwrap();
    *current = next;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_pause_fences_predecessor_writers_through_exact_publication() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

    let (client, name) = database("pause_writer_fence").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, "agt_pause_writer");
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    insert_agent(&store, &agent, QUIET_AT).await;
    let stale_turn = begin_stored_conversation_turn(&store, agent.clone()).await;
    let at = layer2_core::now_rfc3339();
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (session, pausing, lease) = match store
        .stage_retained_pause_with_agents(
            scope,
            &parent,
            RetainedPause {
                operation_id: "fixture-pause-writer",
                owner_member: "fixture-pause-worker",
                owner_epoch: 1,
                at: &at,
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("retained Pause domain refusal: {error}"),
        Err(ApplyError::Driver(error)) => panic!("retained Pause transaction failed: {error}"),
    };
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));

    assert_eq!(
        peer.get_sandbox(&parent.id).await.unwrap(),
        Some(pausing.clone())
    );
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let context = peer
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.lease, lease);
    assert_eq!(context.lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(context.lease.phase, OpExecPhase::Executing);
    let parked = peer.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert!(parked.work.lease.is_none());
    assert_eq!(
        parked.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    let parked_history = peer.agent_log(&agent.id, 0, 20).await.unwrap();
    assert_eq!(parked_history.len(), 2);
    assert!(matches!(
        parked_history.last().unwrap().kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Paused
        }
    ));
    assert_eq!(
        peer.commit_agent_conversation(stale_turn.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        peer.begin_workspace_removal(&workspace.id, &parent.owner, at.clone())
            .await,
        Err(SandboxStoreError::WorkspaceRemovalSandboxPaused)
    );
    assert_eq!(
        peer.admit_workspace(workspace_admission(super::workspace(
            &pausing,
            "wks_pause_writer_new",
            "new-project",
        )))
        .await,
        Err(SandboxStoreError::SandboxNotReady)
    );

    let runtime = parent.runtime.as_ref().unwrap();
    let home = pausing.retained_home_recovery().unwrap();
    let proof = layer2_core::profiles::content_digest(&(runtime, &home.home_identity)).unwrap();
    assert!(matches!(
        peer.publish_retained_pause(&context, &proof, |current| {
            assert_eq!(current, &pausing);
            let mut paused = current.clone();
            paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
            paused.lifecycle.operation = None;
            paused
                .transition(SandboxStatus::Paused, at.clone(), None)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            paused
                .validate()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(paused)
        })
        .await
        .unwrap(),
        Confirmed::Applied(())
    ));
    assert!(matches!(
        store
            .publish_retained_pause(&context, &proof, |_| panic!("original Pause must replay"))
            .await
            .unwrap(),
        Confirmed::Replayed(())
    ));
    assert!(matches!(
        store
            .publish_retained_pause(&context, &"f".repeat(64), |_| panic!(
                "changed receipt cannot publish"
            ))
            .await
            .unwrap(),
        Confirmed::Superseded
    ));
    assert_eq!(
        store.commit_agent_conversation(stale_turn).await,
        Err(SandboxStoreError::Conflict)
    );
    let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.suspended_runtime.as_deref(), Some(runtime));
    assert_eq!(paused.lifecycle.home, parent.lifecycle.home);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(parked));
    assert_eq!(
        store.agent_log(&agent.id, 0, 20).await.unwrap(),
        parked_history
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert_eq!(
        store
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Pausing,
                    to: SandboxStatus::Paused
                }
            ))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

async fn assert_no_writer_claims(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
) {
    assert!(store
        .claim_sandbox_work(
            &parent.id,
            "writer",
            TWO_MINUTES.into(),
            work_lease_deadline()
        )
        .await
        .unwrap()
        .is_none());
    assert!(store
        .claim_workspace_work(
            &workspace.id,
            "writer",
            TWO_MINUTES.into(),
            work_lease_deadline()
        )
        .await
        .unwrap()
        .is_none());
    assert!(store
        .claim_agent_work(
            &agent.id,
            "writer",
            TWO_MINUTES.into(),
            "2026-09-05T00:03:00Z".into()
        )
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn inactivity_pause_refuses_pending_and_expired_child_writer_work() {
    use layer2_core::sandbox::store::{
        SandboxInactivityPauseRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
    };
    use layer2_core::sandbox::{InactivityPauseRefusal, WorkspaceWorkLease};

    for (agent_writer, expired) in [(true, false), (true, true), (false, false), (false, true)] {
        let (client, name) = database("pause_pending_writer").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut agent = ready_agent(&parent, "agt_pause_pending_writer");
        let mut workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
        store.create_workspace(workspace.clone()).await.unwrap();
        insert_agent(&store, &agent, QUIET_AT).await;
        let request = SandboxInactivityPauseRequest {
            sandbox_id: parent.id.clone(),
            requested_at: "2026-09-05T00:30:00Z".into(),
            pause_after_seconds: 900,
            auto_pause_enabled: false,
            expected_policy_revision: None,
            cause: Default::default(),
        };
        let before = store
            .preview_inactivity_pause_with_reason(request.clone())
            .await
            .unwrap();
        assert_eq!(before.outcome, SandboxMaintenanceOutcome::Scheduled);
        assert_eq!(before.refusal, None);
        let refusal = if agent_writer {
            let revision = agent.revision;
            agent.work = AgentWorkState::new(AgentWorkStep::CloseProcess, NOW.into());
            if expired {
                agent.work.claim("old".into(), NOW, MINUTE.into()).unwrap();
            }
            agent.revision += 1;
            store.save_agent(revision, agent.clone()).await.unwrap();
            InactivityPauseRefusal::PendingAgentWork
        } else {
            let revision = workspace.revision;
            workspace.work = WorkspaceWorkState::new(NOW.into());
            workspace.status = WorkspaceStatus::Removing;
            if expired {
                workspace.work.lease = Some(WorkspaceWorkLease {
                    holder: "old".into(),
                    fence: workspace.work.next_fence,
                    expires_at: MINUTE.into(),
                });
                workspace.work.next_fence += 1;
            }
            workspace.revision += 1;
            store
                .save_workspace(revision, workspace.clone())
                .await
                .unwrap();
            InactivityPauseRefusal::PendingWorkspaceWork
        };
        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        let after = peer
            .preview_inactivity_pause_with_reason(request.clone())
            .await
            .unwrap();
        assert_eq!(after.outcome, SandboxMaintenanceOutcome::NotEligible);
        assert_eq!(after.refusal, Some(refusal));
        assert_eq!(
            peer.schedule_inactivity_pause(request).await.unwrap(),
            SandboxMaintenanceOutcome::NotEligible
        );
        assert_eq!(
            peer.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(
            peer.get_workspace(&workspace.id).await.unwrap(),
            Some(workspace)
        );
        assert_eq!(peer.get_agent(&agent.id).await.unwrap(), Some(agent));
        assert!(peer
            .sandbox_events(&parent.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
        client.database(&name).drop().await.unwrap();
    }
}
