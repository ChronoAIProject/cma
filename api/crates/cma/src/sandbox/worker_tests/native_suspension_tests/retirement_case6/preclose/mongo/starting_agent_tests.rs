use super::SealedFixture;
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::sandbox::worker_tests::{
    lifecycle_recovery_tests, native_suspension_tests::retirement_tests::assert_seal_rollback,
    retirement_checkpoint_tests::settle_single_retirement_home,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, SandboxStore, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{
    AgentCleanupDebt, AgentLogKind, AgentStatus, AgentWorkStep, SandboxStatus, WorkspaceStatus,
    Worktree, WorktreeStatus,
};
use mongodb::bson::{doc, DateTime, Document};
use std::time::{Duration, SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    exercise(false, StartupBoundary::Unattempted).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn segmented_retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    exercise(true, StartupBoundary::Unattempted).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_waits_when_the_old_add_worktree_intent_committed_first() {
    for segmented in [false, true] {
        exercise(segmented, StartupBoundary::WorktreeIntent).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_waits_for_a_claim_with_a_legacy_journal() {
    for segmented in [false, true] {
        exercise(segmented, StartupBoundary::LegacyJournal).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_waits_for_prepared_or_prior_incarnation_claims() {
    for segmented in [false, true] {
        for boundary in [
            StartupBoundary::PreparedClaim,
            StartupBoundary::PreparedIntent,
            StartupBoundary::PriorIncarnation,
        ] {
            exercise(segmented, boundary).await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_refuses_a_starting_agent_with_a_mismatched_open_digest() {
    exercise(false, StartupBoundary::MismatchedDigest).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_and_retirement_settle_after_a_lost_first_open_reply() {
    for segmented in [false, true] {
        exercise(segmented, StartupBoundary::LostReply).await;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupBoundary {
    Unattempted,
    WorktreeIntent,
    LegacyJournal,
    PreparedClaim,
    PreparedIntent,
    PriorIncarnation,
    MismatchedDigest,
    LostReply,
}

async fn exercise(segmented: bool, boundary: StartupBoundary) {
    let fixture = SealedFixture::open("starting").await;
    let mut fixture = SealedFixture {
        store: fixture.store.with_segment_adoption_enabled(segmented),
        ..fixture
    };
    let now = SystemTime::now();
    let workspace = lifecycle_recovery_tests::workspace_for(&fixture.child, now);
    fixture
        .store
        .create_workspace(workspace.clone())
        .await
        .unwrap();
    fixture
        .store
        .create_worktree(Worktree {
            id: fixture.child.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: fixture.parent.id.clone(),
            owner: fixture.parent.owner.clone(),
            name: "starting".into(),
            path: format!("{}/.worktrees/starting", workspace.path),
            branch: "cma/starting".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(fixture.child.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    let command = fixture
        .store
        .seed_b5_startup_command(&fixture.parent, &fixture.child)
        .await;
    let command_id = command.receipt.envelope.command_id;
    fixture.child.status = AgentStatus::Starting;
    fixture.child.conversation.conversation_id = None;
    fixture.child.conversation.runtime_generation = None;
    fixture.child.ready_at = None;
    fixture
        .child
        .work
        .schedule(AgentWorkStep::OpenConversation, rfc3339_at(now));
    if matches!(
        boundary,
        StartupBoundary::WorktreeIntent
            | StartupBoundary::PreparedIntent
            | StartupBoundary::MismatchedDigest
            | StartupBoundary::LostReply
    ) {
        let step = if boundary == StartupBoundary::WorktreeIntent {
            AgentWorkStep::AddWorktree
        } else {
            AgentWorkStep::OpenConversation
        };
        fixture.child.work.cleanup_debt.push(AgentCleanupDebt {
            step,
            operation_id: format!("fixture-startup-{}-1", fixture.child.id),
            request_sha256: if boundary == StartupBoundary::MismatchedDigest {
                "f".repeat(64)
            } else {
                "a".repeat(64)
            },
        });
    }
    let fence = fixture.store.seed_b5_claimed_start(&fixture.child).await;
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! { "_id": fixture.child.id.as_str() };
    let legacy = match boundary {
        StartupBoundary::LegacyJournal => {
            Some(doc! { "$unset": { "record.work.cleanup_debt": "" } })
        }
        StartupBoundary::PreparedClaim | StartupBoundary::PreparedIntent => Some(doc! {
            "$set": { "record.work.warm_conversation_id": "fixture-prepared-conversation",
                      "record.work.resolved_skills": [] }
        }),
        StartupBoundary::PriorIncarnation => {
            Some(doc! { "$set": { "record.work.pre_restart_command_order": 1_i64 } })
        }
        _ => None,
    };
    if let Some(legacy) = legacy {
        assert_eq!(
            agents
                .update_one(filter, legacy)
                .await
                .unwrap()
                .matched_count,
            1
        );
    }
    if segmented {
        crate::store::skill_result_test_support::enable_segments(&fixture.store, &fixture.child)
            .await;
    }
    let existing = fixture
        .store
        .agent_log(&fixture.child.id, 0, 100)
        .await
        .unwrap();
    assert!(!existing
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. })));
    let request = fixture.request("fixture-startup-retire");
    if boundary == StartupBoundary::Unattempted && !segmented {
        assert_seal_rollback(&fixture.database, &fixture.store, &fixture.parent, &request).await;
    }
    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    let closed = fixture
        .store
        .get_agent(&fixture.child.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed.status, AgentStatus::Deleted, "{boundary:?}");
    assert!(closed.conversation.conversation_id.is_none());
    assert!(closed.conversation.runtime_generation.is_none());
    assert!(closed.work.lease.is_none());
    assert_eq!(
        fixture
            .store
            .get_worktree(&fixture.child.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed,
    );
    assert_eq!(
        fixture
            .store
            .get_workspace(&workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed,
    );
    let history = fixture
        .store
        .agent_log(&fixture.child.id, 0, 100)
        .await
        .unwrap();
    assert!(history.starts_with(&existing));
    assert!(matches!(
        history.last().unwrap().kind,
        AgentLogKind::Deleted
    ));
    fixture
        .store
        .assert_b5_startup_interrupted(&fixture.child.id, &command_id, None)
        .await;
    fixture
        .store
        .assert_b5_old_start_refused(&fixture.child.id, fence)
        .await;
    assert_eq!(
        fixture.store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone()),
    );
    assert_eq!(fixture.snapshot().await, committed);
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let now_ms = DateTime::now().timestamp_millis();
    assert_eq!(
        fixture
            .store
            .publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    assert_eq!(
        fixture
            .store
            .get_sandbox(&fixture.parent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Retiring
    );
    settle_single_retirement_home(&fixture.store, &fixture.parent.id, now_ms).await;
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    assert_eq!(
        fixture.store.get_agent(&fixture.child.id).await.unwrap(),
        Some(closed)
    );
    fixture.database.drop().await.unwrap();
}

pub(in crate::sandbox::worker_tests::native_suspension_tests::retirement_case6) async fn exercise_worktree_intent(
) {
    exercise(false, StartupBoundary::WorktreeIntent).await;
}
