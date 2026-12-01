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
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for transactional in [false, true] {
        let (parent, workspace, agent) =
            capture_fixture(&store, &format!("retire_{transactional}")).await;
        let mut capturing = parent.clone();
        capturing.begin_checkpoint_capture(NOW.into()).unwrap();
        store
            .commit_sandbox_lifecycle(begin(&parent))
            .await
            .unwrap();
        let mut retiring = capturing.clone();
        let retire = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
            capturing.operation_lease(),
            format!("retire-{}", capturing.id),
            layer2_core::sandbox::lifecycle::MajorOpKind::RetireSandbox,
            "capture-retirement".into(),
            i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
        )
        .unwrap();
        retiring
            .begin_retirement(NOW.into(), retire.clone())
            .unwrap();
        if transactional {
            store
                .commit(SandboxTransaction::SaveSandboxAndAppend {
                    command_revival: None,
                    released_runtime: None,
                    expected_revision: capturing.revision,
                    sandbox: Box::new(retiring.clone()),
                    event_at: NOW.into(),
                    event: SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Active,
                        to: SandboxStatus::Retiring,
                    },
                })
                .await
                .unwrap();
        } else {
            store
                .save_sandbox(capturing.revision, retiring.clone())
                .await
                .unwrap();
        }
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(retiring.clone())
        );
        assert_eq!(retiring.in_flight_operation(), Some(&retire));
        assert_eq!(
            retiring.lifecycle.checkpoint_capture,
            capturing.lifecycle.checkpoint_capture
        );
        assert_no_writer_claims(&store, &retiring, &workspace, &agent).await;
    }
    client.database(&name).drop().await.unwrap();
}
