use super::cleanup_scheduling_tests::{admit_stopped, ScopedDeleteFixture};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::native_retire::{RetirementPublication, RetirementReceipt};
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentControlResult, AgentControlStoreError};
use layer2_core::sandbox::{
    plan_agent_worktree_recovery, AgentCleanupDebt, AgentWorktreeRecoveryContext, TypedFailure,
};
use layer2_core::{Authorization, Caller, Capability};
use layer3_adapter::WorktreeRequest;

mod paused_stop;
mod public_api;
mod stopped_worktree;

async fn assert_preparing_physical_stop_refused(
    fixture: &ScopedDeleteFixture,
    source: &Harness,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
    candidate: &layer2_core::agent_ownership::ScopedCandidate<AgentId>,
) {
    use layer2_core::sandbox::store::{
        AgentWorkPublicationLineage, AgentWorkPublicationParents, SandboxStoreError,
    };
    use mongodb::bson::{doc, Document};
    let store = &fixture.harness.store;
    let agent = fixture.harness.stored(&candidate.id).await;
    let workspaces = fixture.database.collection::<Document>("workspaces");
    assert_eq!(workspaces.update_one(doc! {"_id": agent.workspace_id.as_str()}, doc! {"$set": {"status": "preparing", "record.status": "preparing", "work_pending": true}}).await.unwrap().matched_count, 1);
    let lease = store
        .claim_before_local_settlement_for_test(candidate, scope.member_instance_id)
        .await;
    let claimed = fixture.harness.stored(&candidate.id).await;
    assert_eq!(claimed.operation_lease(), Some(&lease));
    let parent = store
        .get_sandbox(&claimed.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let tree = store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Preparing);
    let before = fixture.row(&claimed.id).await;
    let history = store.agent_log(&claimed.id, 0, 32).await.unwrap();
    let (_, ack) = public_api::bootstrap_stop_ack(source, &claimed.id, &workspace.id, &lease).await;
    assert_eq!(
        store
            .settle_scoped_owner_stop(
                &claimed,
                &lease,
                &ack,
                &AgentWorkPublicationParents {
                    sandbox_revision: parent.revision,
                    workspace_revision: workspace.revision,
                    worktree_revision: tree.revision,
                    lineage: AgentWorkPublicationLineage::Authorized,
                },
                layer2_core::now_rfc3339()
            )
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(fixture.row(&claimed.id).await, before);
    assert_eq!(store.agent_log(&claimed.id, 0, 32).await.unwrap(), history);
    assert_eq!(fixture.harness.stored(&claimed.id).await, claimed);
}

use paused_stop::{
    park_parent, publish_retirement, release_original_home, seal_retirement, stop_lease,
    stop_request,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_sandbox_deletes_an_agent_stopped_during_first_worktree_creation() {
    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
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
    let starting = &admission.creation().agent;
    let startup = fixture.lease(&starting.id).await;
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    let tree = harness
        .store
        .get_worktree(&starting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Creating);
    let stopping = harness
        .store
        .schedule_agent_stop(stop_request(starting, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    assert!(stop_lease(&stopping).op_fence > startup.op_fence);
    let candidate = fixture.candidate(&starting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&starting.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert!(stopped.operation_lease().is_none());
    assert!(stopped.has_no_runtime_effects());

    park_parent(harness, &stopped, false).await;
    let before_seal = harness.backend.requests().await;
    let receipt = seal_retirement(&harness.store, &stopped).await;
    assert_eq!(harness.backend.requests().await, before_seal);
    assert_retirement_pending(&fixture, &receipt, true).await;
    finish_retirement(&fixture, &receipt).await;

    let deleted = harness.stored(&stopped.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.operation_lease().is_none());
    assert_eq!(deleted.work.original_open, stopped.work.original_open);
    assert_eq!(deleted.work.receipts, stopped.work.receipts);
    assert_eq!(deleted.conversation.conversation_id, None);
    assert_worktree_removed(&fixture, &tree.id).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_sandbox_agent_delete_removes_records_without_recreating_runtime_or_fabricating_receipts(
) {
    for (remove_runtime, retained_turn) in [(true, false), (true, true), (false, true)] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let mut stopped = admit_stopped(&fixture, "retired-delete").await;
        let retained_turn_sequence = if retained_turn {
            let turn = retain_retirement_history(&fixture, &stopped).await;
            stopped = harness.stored(&stopped.id).await;
            assert_eq!(stopped.conversation.active_turn, Some(turn));
            Some(turn)
        } else {
            None
        };
        let before = harness.store.agent_log(&stopped.id, 0, 40).await.unwrap();
        park_parent(harness, &stopped, false).await;
        if remove_runtime {
            harness.adapter.teardown(&harness.runtime).await.unwrap();
        }
        let requests = harness.backend.requests().await;
        let receipt = seal_retirement(&harness.store, &stopped).await;
        assert_retirement_pending(&fixture, &receipt, !remove_runtime).await;
        let deleted = harness.stored(&stopped.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.work.original_open, stopped.work.original_open);
        assert_eq!(deleted.work.receipts, stopped.work.receipts);
        assert_eq!(
            deleted.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        assert_eq!(deleted.conversation.active_turn, None);
        let after = harness.store.agent_log(&stopped.id, 0, 40).await.unwrap();
        assert!(after.starts_with(&before));
        let interrupted = after[before.len()..]
            .iter()
            .filter_map(|entry| match entry.kind {
                AgentLogKind::TurnInterrupted { turn_sequence } => Some(turn_sequence),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            interrupted,
            retained_turn_sequence.into_iter().collect::<Vec<_>>()
        );
        let replay = harness
            .store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&deleted),
                requested_at: layer2_core::now_rfc3339(),
            })
            .await
            .unwrap();
        assert!(matches!(replay, AgentControlResult::Existing(agent) if agent == deleted));
        assert_eq!(
            harness.store.agent_log(&stopped.id, 0, 40).await.unwrap(),
            after
        );
        assert_eq!(harness.backend.requests().await, requests);
        assert_worktree_removed(&fixture, &deleted.worktree_id).await;
        if remove_runtime {
            release_original_home(harness, &receipt).await;
            assert!(matches!(
                publish_retirement(&harness.store, &receipt).await,
                RetirementPublication::Retired { .. }
            ));
        }
        fixture.database.drop().await.unwrap();
    }
}

async fn retain_retirement_history(fixture: &ScopedDeleteFixture, stopped: &Agent) -> u64 {
    use layer2_core::sandbox::AgentLogEntry;
    use mongodb::bson::{doc, serialize_to_document, Document};

    // Model a historical Stop that retained an unfinished turn and its exact history.
    let turn = stopped.conversation.last_seq + 1;
    let history = fixture.database.collection::<Document>("agent_log");
    for (seq, kind) in [
        (
            turn,
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: turn,
                origin_key: None,
            },
        ),
        (
            turn + 1,
            AgentLogKind::OwnerMessage {
                content: "Retained retirement test turn".into(),
            },
        ),
    ] {
        let entry: AgentLogEntry = AgentLogEntry {
            agent_id: stopped.id.clone(),
            seq,
            appended_at: stopped.stopped_at.clone().unwrap(),
            kind,
        };
        history
            .insert_one(doc! {
                "_id": format!("{}:{seq:020}", stopped.id), "document_schema_version": 1_i64,
                "agent_id": stopped.id.as_str(), "seq": i64::try_from(seq).unwrap(),
                "record": serialize_to_document(&entry).unwrap(),
            })
            .await
            .unwrap();
    }
    let end = i64::try_from(turn + 1).unwrap();
    let revision = i64::try_from(stopped.revision + 1).unwrap();
    assert_eq!(fixture.database.collection::<Document>("agents").update_one(
        doc! {"_id": stopped.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap()},
        doc! {"$set": {"revision": revision, "record.revision": revision,
            "last_seq": end, "record.conversation.last_seq": end,
            "record.conversation.active_turn": i64::try_from(turn).unwrap()},
            "$unset": {"agent_log_integrity_v1": "", "agent_message_checkpoint": ""}},
    ).await.unwrap().matched_count, 1);
    turn
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_home_settles_failed_worktree_debt_only_after_observing_runtime_absence() {
    for (remove_runtime, release_home, changed) in [
        (true, true, None),
        (false, true, None),
        (true, false, None),
        (true, true, Some("operation")),
        (true, true, Some("digest")),
    ] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let mut failed = harness.admit("retired-first-worktree", Vec::new()).await;
        let mut tree = harness
            .store
            .get_worktree(&failed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let request = WorktreeRequest::new(
            format!("worktree:{}:{}:add:v1", harness.workspace.name, tree.name),
            harness.workspace.name.clone(),
            tree.name.clone(),
            tree.base_commit.clone(),
        );
        let agent_revision = failed.revision;
        let tree_revision = tree.revision;
        let at = layer2_core::now_rfc3339();
        failed.work.settle(at.clone());
        failed
            .fail(
                TypedFailure {
                    class: "agent_runtime_rejected".into(),
                    detail: "runtime_mutation_outcome_unknown: synthetic Worktree refusal".into(),
                },
                at.clone(),
            )
            .unwrap();
        let mut debt = AgentCleanupDebt::worktree(request.operation_id, request.request_sha256);
        match changed {
            Some("operation") => debt.operation_id = "worktree:project:wt-2:add:v1".into(),
            Some("digest") => debt.request_sha256 = "b".repeat(64),
            None => {}
            _ => unreachable!(),
        }
        failed.work.cleanup_debt.push(debt.clone());
        tree.transition(WorktreeStatus::Failed).unwrap();
        harness
            .store
            .save_worktree(tree_revision, tree.clone())
            .await
            .unwrap();
        let authority = fixture
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: failed.id.clone(),
                sandbox_id: failed.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        authority
            .run(harness.store.save_agent(agent_revision, failed.clone()))
            .await
            .unwrap()
            .unwrap();
        let workspace = harness
            .store
            .get_workspace(&failed.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let sandbox = harness
            .store
            .get_sandbox(&failed.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let caller = Caller::new(
            failed.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let recovery = plan_agent_worktree_recovery(
            AgentWorktreeRecoveryContext {
                agent: &failed,
                worktree: &tree,
                workspace: &workspace,
                sandbox: &sandbox,
                caller: &caller,
                live_agents: 0,
            },
            "first-worktree-recovery",
            &WorktreeId::generate(),
            at,
        );
        if changed.is_some() {
            assert!(matches!(
                recovery,
                Err(AgentControlStoreError::WorktreeRecoveryConflict)
            ));
        } else {
            let planned = recovery.unwrap().expect("exact Worktree debt");
            let evidence = &planned
                .agent
                .work
                .worktree_recoveries
                .last()
                .unwrap()
                .original_cleanup_debt;
            assert_eq!(evidence.operation_id, debt.operation_id);
            assert_eq!(evidence.request_sha256, debt.request_sha256);
        }
        park_parent(harness, &failed, false).await;
        if remove_runtime {
            harness.adapter.teardown(&harness.runtime).await.unwrap();
        }
        let before = harness.backend.requests().await;
        let receipt = seal_retirement(&harness.store, &failed).await;
        assert_retirement_pending(&fixture, &receipt, !remove_runtime).await;
        let deleted = harness.stored(&failed.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.work.cleanup_debt, failed.work.cleanup_debt);
        assert_eq!(deleted.work.receipts, failed.work.receipts);
        assert_worktree_removed(&fixture, &tree.id).await;
        if remove_runtime && release_home {
            release_original_home(harness, &receipt).await;
            assert!(matches!(
                publish_retirement(&harness.store, &receipt).await,
                RetirementPublication::Retired { .. }
            ));
        }
        assert_eq!(harness.backend.requests().await, before);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_sandbox_workspace_removal_requires_provider_absence_and_finishes_pending_work() {
    for remove_runtime in [true, false] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let stopped = admit_stopped(&fixture, "retired-workspace").await;
        park_parent(harness, &stopped, false).await;
        if remove_runtime {
            harness.adapter.teardown(&harness.runtime).await.unwrap();
        }
        let before = harness.backend.requests().await;
        let receipt = seal_retirement(&harness.store, &stopped).await;
        assert_retirement_pending(&fixture, &receipt, !remove_runtime).await;
        let workspace = harness
            .store
            .get_workspace(&stopped.workspace_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.status, WorkspaceStatus::Removed);
        assert!(workspace.removed_at.is_some());
        assert_worktree_removed(&fixture, &stopped.worktree_id).await;
        if remove_runtime {
            release_original_home(harness, &receipt).await;
            assert!(matches!(
                publish_retirement(&harness.store, &receipt).await,
                RetirementPublication::Retired { .. }
            ));
        }
        assert_eq!(harness.backend.requests().await, before);
        fixture.database.drop().await.unwrap();
    }
}

async fn assert_retirement_pending(
    fixture: &ScopedDeleteFixture,
    receipt: &RetirementReceipt,
    runtime_present: bool,
) {
    let harness = &fixture.harness;
    let inventory = harness.adapter.runtime_inventory().await.unwrap();
    assert_eq!(
        inventory
            .iter()
            .any(|runtime| runtime.sandbox_id == receipt.sandbox_id.as_str()),
        runtime_present,
    );
    assert_eq!(
        publish_retirement(&harness.store, receipt).await,
        RetirementPublication::Pending,
    );
    let parent = harness
        .store
        .get_sandbox(&receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert!(parent.purge_after.is_none());
}

async fn finish_retirement(fixture: &ScopedDeleteFixture, receipt: &RetirementReceipt) {
    let harness = &fixture.harness;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let after_teardown = harness.backend.requests().await;
    release_original_home(harness, receipt).await;
    assert!(matches!(
        publish_retirement(&harness.store, receipt).await,
        RetirementPublication::Retired { .. }
    ));
    assert_eq!(harness.backend.requests().await, after_teardown);
}

async fn assert_worktree_removed(fixture: &ScopedDeleteFixture, id: &WorktreeId) {
    assert_eq!(
        fixture
            .harness
            .store
            .get_worktree(id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed,
    );
}
