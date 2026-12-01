use super::*;

mod maintenance;

use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use mongodb::bson::{doc, Document};

async fn retain_transition(
    fixture: &RetainedConnectionFixture,
    agent: &Agent,
    status: SandboxStatus,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> ActiveOpLease {
    let parent = fixture
        .scope
        .harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let mut lease = ActiveOpLease::successor(
        parent.operation_lease(),
        format!("{}-reopen", agent.sandbox_id),
        kind,
        "fixture-member".into(),
        now,
    )
    .unwrap();
    lease.phase = phase;
    let changed = fixture
        .scope
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": agent.sandbox_id.as_str(), "status": "active"},
            doc! {"$set": {
                "status": status.as_str(), "record.status": status.as_str(),
                "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    lease
}

async fn publish_active(fixture: &RetainedConnectionFixture, agent: &Agent, lease: &ActiveOpLease) {
    let changed = fixture
        .scope
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": agent.sandbox_id.as_str(), "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap()},
            doc! {"$set": {
                "status": "active", "record.status": "active",
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn persisted_connection_retry_waits_for_revive_or_rotation_publication() {
    for (status, kind) in [
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
    ] {
        let (scope, receiver) = scoped_receiver().await;
        let fixture = RetainedConnectionFixture::from_scope(scope);
        let ready = fixture.ready("retained-connection-publication").await;
        let harness = &fixture.scope.harness;
        let target = Harness::<MongoSandboxStore>::target(&ready);
        let fence = fixture.settled_fence(&ready.id).await;
        let operation =
            retain_transition(&fixture, &ready, status, kind, OpExecPhase::Executing).await;
        assert_eq!(fixture.reconcile().await.unwrap(), 0);
        assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
        assert_eq!(harness.stored(&ready.id).await, ready);
        assert!(harness.registry.resolve(&target).is_none());
        publish_active(&fixture, &ready, &operation).await;
        assert_eq!(fixture.reconcile().await.unwrap(), 1);
        assert_eq!(harness.stored(&ready.id).await, ready);
        assert_eq!(fixture.settled_fence(&ready.id).await, fence);
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        assert!(harness.registry.resolve(&target).is_some());
        fixture.scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconciliation_does_not_publish_during_either_restore_execution_phase() {
    for (status, kind) in [
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
    ] {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let (scope, receiver) = scoped_receiver().await;
            let fixture = RetainedConnectionFixture::from_scope(scope);
            let ready = fixture.ready("restore-phase-recovery").await;
            let harness = &fixture.scope.harness;
            let target = Harness::<MongoSandboxStore>::target(&ready);
            let lease = retain_transition(&fixture, &ready, status, kind, phase).await;
            assert_eq!(fixture.reconcile().await.unwrap(), 0);
            assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
            assert!(harness.registry.resolve(&target).is_none());
            publish_active(&fixture, &ready, &lease).await;
            assert_eq!(fixture.reconcile().await.unwrap(), 1);
            assert_eq!(fixture.reconcile().await.unwrap(), 0);
            assert_eq!(harness.stored(&ready.id).await, ready);
            assert!(harness.registry.resolve(&target).is_some());
            fixture.scope.database.drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restored_connection_does_not_admit_unrestored_or_foreign_identity() {
    for invalid in [
        "generation",
        "conversation",
        "member",
        "phase",
        "dispatch",
        "credential",
    ] {
        let (scope, receiver) = scoped_receiver().await;
        let fixture = RetainedConnectionFixture::from_scope(scope);
        let ready = fixture.ready("invalid-retained-connection").await;
        let harness = &fixture.scope.harness;
        let target = Harness::<MongoSandboxStore>::target(&ready);
        let original_fence = fixture.settled_fence(&ready.id).await;
        // Establish the exact candidate, then vary one identity or admission boundary.
        let (collection, id, changes) = match invalid {
            "generation" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.conversation_generation": 999_i64},
            ),
            "conversation" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.conversation_id": "different-conversation"},
            ),
            "member" => (
                "sandboxes",
                ready.sandbox_id.as_str(),
                doc! {"record.runtime.boot_id": "different-boot"},
            ),
            "phase" => {
                retain_transition(
                    &fixture,
                    &ready,
                    SandboxStatus::Reviving,
                    MajorOpKind::ReviveSandbox,
                    OpExecPhase::Executing,
                )
                .await;
                (
                    "agents",
                    ready.id.as_str(),
                    doc! {"runtime_attachment.conversation_id": target.conversation_id.clone()},
                )
            }
            "dispatch" => (
                "agents",
                ready.id.as_str(),
                doc! {"record.requested_stop_reason": "owner"},
            ),
            "credential" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.runtime_id": "different-runtime"},
            ),
            _ => unreachable!(),
        };
        let result = fixture
            .scope
            .database
            .collection::<Document>(collection)
            .update_one(doc! {"_id": id}, doc! {"$set": changes})
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        assert_eq!(fixture.reconcile().await.unwrap(), 0, "{invalid}");
        assert_eq!(receiver.count(ReceiverEffect::Attach), 0, "{invalid}");
        assert!(harness.registry.resolve(&target).is_none(), "{invalid}");
        assert_eq!(fixture.settled_fence(&ready.id).await, original_fence);
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        fixture.scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn connection_recovery_still_waits_for_checkpoint_writer_resumption() {
    use super::connection_recovery_cases::RetainedConnectionFixture;
    use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::{
        SandboxLifecycleCommand, SandboxLifecycleCommandResult, SandboxLifecycleCommandStore as _,
    };

    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let harness = &fixture.scope.harness;
    let ready = fixture.ready("connection-during-retained-pause").await;
    let target = Harness::<MongoSandboxStore>::target(&ready);
    let settled_fence = fixture.settled_fence(&ready.id).await;
    let command = harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            ready.sandbox_id.clone(),
            ready.owner.clone(),
            layer2_core::now_rfc3339(),
            None,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(pause) = command else {
        panic!("acknowledged Pause must own the writer-quiescence boundary");
    };
    assert_eq!(pause.sandbox.status, SandboxStatus::Pausing);
    let operation = pause.sandbox.operation_lease().unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    let before = harness.stored(&ready.id).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(fixture.settled_fence(&ready.id).await, settled_fence);
    assert_eq!(harness.stored(&ready.id).await, before);
    assert!(harness.registry.resolve(&target).is_none());
    fixture.scope.database.drop().await.unwrap();
}
