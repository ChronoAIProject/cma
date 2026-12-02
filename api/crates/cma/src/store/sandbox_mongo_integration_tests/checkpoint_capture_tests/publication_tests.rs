use crate::sandbox::native_retire::{original_native_runtime_id, RetireRequest, RetirementOutcome};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use layer2_core::sandbox::store::{SandboxCheckpointAgentGuard, SandboxCheckpointMutation};
use layer2_core::sandbox::{SandboxCheckpointConversation, SandboxCheckpointRef};
use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
use sha2::{Digest, Sha256};

use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn active_checkpoint_publication_preserves_the_exact_writer_resume_debt() {
    let (client, name) = database("active_checkpoint_publication").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, _, agent) = capture_fixture(&store, "publication").await;
    let request = begin(&parent);
    store
        .commit_sandbox_lifecycle(request.clone())
        .await
        .unwrap();
    let mut current = request.sandbox;
    let mut claimed = current.clone();
    claimed
        .claim_checkpoint_capture("capture".into(), NOW.into(), MINUTE.into())
        .unwrap();
    advance_capture(&store, &mut current, claimed).await;
    let debt = current
        .lifecycle
        .checkpoint_capture
        .as_ref()
        .unwrap()
        .clone();
    let archive = b"checkpoint conversation archive".to_vec();
    let conversation = SandboxCheckpointConversation::new(
        agent.id.clone(),
        agent.conversation.conversation_id.as_deref().unwrap(),
        ConversationSnapshot {
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            archive_sha256: format!("{:x}", Sha256::digest(&archive)),
            archive,
        },
    )
    .unwrap();
    let checkpoint = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: debt.checkpoint_epoch,
            object_reference: "checkpoints/capture/publication".into(),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[conversation],
        NOW,
    )
    .unwrap();
    let mut next = current.clone();
    next.publish_captured_checkpoint(
        checkpoint.clone(),
        "capture",
        debt.work.lease.as_ref().unwrap().fence,
        NOW.into(),
    )
    .unwrap();
    store
        .publish_sandbox_checkpoint(SandboxCheckpointMutation {
            guard: SandboxMutationGuard::capture(&current),
            agents: vec![SandboxCheckpointAgentGuard::capture(&agent)],
            nonblocking: false,
            checkpoint: checkpoint.clone(),
            sandbox: next.clone(),
            appended_at: NOW.into(),
        })
        .await
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(next.clone())
    );
    assert_eq!(next.lifecycle.checkpoints.latest, Some(checkpoint));
    let release = next.lifecycle.checkpoint_capture.as_ref().unwrap();
    assert_eq!(release.capture_id, debt.capture_id);
    assert_eq!(release.started_at, debt.started_at);
    assert_eq!(
        release.phase,
        layer2_core::sandbox::SandboxCheckpointCapturePhase::ResumeWriters
    );
    assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(agent));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_preserves_checkpoint_custody_without_unblocking_claims() {
    let (client, name) = database("capture_retirement_transfer").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = active_sandbox("sbx_capture_retiring");
    let home = native_home(&parent.id);
    parent.runtime.as_mut().unwrap().runtime_id = original_native_runtime_id(&home).unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.credential.current = None;
    parent.credential.delivered = false;
    parent.work = SandboxWorkState::settled(NOW.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, "agt_capture_retiring");
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    insert_agent(&store, &agent, QUIET_AT).await;
    let capture = begin(&parent);
    let expected_capture = capture
        .sandbox
        .lifecycle
        .checkpoint_capture
        .clone()
        .unwrap();
    store.commit_sandbox_lifecycle(capture).await.unwrap();

    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-during-checkpoint-capture",
        member: "fixture-retiring-manager",
        now_ms: mongodb::bson::DateTime::parse_rfc3339_str(NOW)
            .unwrap()
            .timestamp_millis(),
    };
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal while checkpoint capture holds writer custody");
    };
    let fresh = MongoSandboxStore::open(&client, &name).await.unwrap();
    let retiring = fresh.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(retiring.lifecycle.home, parent.lifecycle.home);
    let expected_lease = ActiveOpLease::successor(
        parent.operation_lease(),
        request.op_id.into(),
        MajorOpKind::RetireSandbox,
        request.member.into(),
        request.now_ms,
    )
    .unwrap();
    assert_eq!(receipt.op_id, expected_lease.op_id);
    assert_eq!(receipt.op_fence, expected_lease.op_fence);
    assert_eq!(retiring.in_flight_operation(), Some(&expected_lease));
    assert_eq!(
        retiring.lifecycle.checkpoint_capture,
        Some(expected_capture)
    );
    assert_no_writer_claims(&fresh, &retiring, &workspace, &agent).await;
    assert_eq!(
        fresh
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fresh.get_sandbox(&parent.id).await.unwrap(), Some(retiring));
    client.database(&name).drop().await.unwrap();
}
