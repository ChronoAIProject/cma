use super::*;
use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::{
    PreparedReceiver, PreparedTransferFixture,
};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{AgentTitle, AgentTitleStore, SetAgentTitleOutcome};
use mongodb::bson::{doc, Document};

mod batch_tests;
#[path = "prepared_pair_tests/continuation_tests.rs"]
mod continuation_tests;

async fn assert_pending(fixture: &PreparedTransferFixture, expected: &Document) {
    assert_eq!(fixture.command().await, *expected);
    let child = fixture
        .store
        .get_agent(&fixture.agent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.status, AgentStatus::Starting);
    assert!(child.conversation.conversation_id.is_none());
    let row = agent_row(fixture).await;
    assert!(row.get("runtime_attachment").is_none());
    assert!(row.get("op_create_prepared_result").is_none());
    assert_eq!(row.get_str("status").unwrap(), "starting");
    let workspace = fixture
        .store
        .get_workspace(&child.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = fixture
        .store
        .get_worktree(&child.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Preparing);
    assert_eq!(worktree.status, WorktreeStatus::Creating);
}

async fn agent_row(fixture: &PreparedTransferFixture) -> Document {
    fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": fixture.agent_id.as_str() })
        .await
        .unwrap()
        .unwrap()
}

async fn assert_published(fixture: &PreparedTransferFixture, original: &Document) -> Document {
    let command = fixture.command().await;
    assert_eq!(command.get("_id"), original.get("_id"));
    assert_eq!(command.get_str("status").unwrap(), "queued");
    let row = agent_row(fixture).await;
    assert_eq!(row.get_str("status").unwrap(), "ready");
    let attachment = row.get_document("runtime_attachment").unwrap();
    let mut expected = fixture.result.clone();
    expected.authority_fence = fixture.operation.lease.op_fence;
    assert_eq!(
        row.get_document("op_create_prepared_result").unwrap(),
        &mongodb::bson::serialize_to_document(&expected).unwrap()
    );
    let agent = fixture
        .store
        .get_agent(&fixture.agent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert_eq!(agent.profile, fixture.lineage.agent_profile);
    assert_eq!(
        agent.conversation.conversation_id.as_deref(),
        Some(expected.receipt.conversation_id.0.as_ref())
    );
    assert_eq!(
        agent.conversation.runtime_generation,
        Some(fixture.operation.runtime_generation)
    );
    let parent = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    let workspace = fixture
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = fixture
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Active);
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    assert_eq!(worktree.status, WorktreeStatus::Ready);
    assert_eq!(worktree.path, expected.receipt.resources.worktree_path);
    assert_eq!(worktree.branch, expected.receipt.resources.branch);
    assert_eq!(worktree.base_commit, expected.receipt.resources.base_commit);
    assert_eq!(
        attachment.get_str("rt_op_id").unwrap(),
        fixture.result.receipt.rt_op_id
    );
    assert_eq!(
        attachment.get_str("conversation_id").unwrap(),
        fixture.result.receipt.conversation_id.to_string()
    );
    assert_eq!(
        attachment.get_str("stream_id").unwrap(),
        fixture.result.receipt.output_stream_id.to_string()
    );
    assert_eq!(
        attachment.get_i64("authority_fence").unwrap(),
        i64::try_from(fixture.operation.lease.op_fence).unwrap()
    );
    command
}

async fn write_create_lease(fixture: &PreparedTransferFixture, lease: &ActiveOpLease) {
    let collection = fixture.database.collection::<Document>("sandboxes");
    let filter = doc! {
        "_id": fixture.parent.id.as_str(),
        "op_lease.op_id": &fixture.operation.lease.op_id,
        "op_lease.op_fence": i64::try_from(fixture.operation.lease.op_fence).unwrap(),
    };
    let row = mongodb::bson::serialize_to_document(lease).unwrap();
    let result = collection
        .update_one(filter, doc! { "$set": { "op_lease": row } })
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

async fn take_over(fixture: &mut PreparedTransferFixture) {
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let mut expired = fixture.operation.lease.clone();
    expired.lease_until_ms = now - 1;
    let successor = expired.take_over("prepared-successor".into(), now).unwrap();
    write_create_lease(fixture, &successor).await;
    fixture.operation.lease = successor;
}

async fn pause_effect(
    fixture: &Arc<PreparedTransferFixture>,
    receiver: &Arc<PreparedReceiver>,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<
        Result<
            crate::sandbox::worker::native_create::PreparedCreateReceipt,
            crate::sandbox::worker::fenced_timeout::PhaseBError,
        >,
    >,
) {
    let (entered, resume) = receiver.pause_after_effect();
    let mut run = tokio::spawn({
        let fixture = fixture.clone();
        let receiver = receiver.clone();
        async move { fixture.execute(receiver).await }
    });
    tokio::time::timeout(Duration::from_secs(8), async {
        tokio::select! {
            entered = entered => entered.expect("the original transfer reached the receiver"),
            outcome = &mut run => panic!("transfer ended before the receipt: {:?}", outcome.err()),
        }
    })
    .await
    .expect("prepared transfer reaches the receiver");
    (resume, run)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_retains_each_legacy_prompt_and_conversation() {
    use crate::sandbox::native_prepared::prepared_create_request;
    use layer3_adapter::wire::v4::CredentialPlan;

    let fixture = PreparedTransferFixture::new().await;
    for prompt in ["", crate::agent_lifecycle::guidance::GITHUB_API_V1] {
        let mut reserved = fixture.lineage.reserved.clone();
        let profile = &mut reserved.plan.workspaces[0].agents[0];
        profile.content.system_prompt = prompt.into();
        profile.digest = layer2_core::profiles::content_digest(&profile.content).unwrap();
        let request = prepared_create_request(
            &fixture.parent,
            &reserved,
            &fixture.operation,
            CredentialPlan {
                value: layer3_adapter::RuntimeCredential::new("synthetic-credential"),
                custody_generation: Some(1),
                github_route: None,
            },
        )
        .unwrap();
        let guidance = request
            .request
            .resources
            .files
            .iter()
            .find(|file| file.path == "AGENTS.md")
            .unwrap();
        assert_eq!(guidance.bytes, prompt.as_bytes());
        assert_eq!(
            request.request.conversation_id,
            fixture.result.receipt.conversation_id
        );
        assert_eq!(
            request.request.resources.agent_id.as_str(),
            fixture.agent_id.as_str()
        );
    }
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_replays_both_resource_fences_with_one_fresh_observation() {
    let fixture = PreparedTransferFixture::new().await;
    let original = fixture.command().await;
    let receiver = fixture.receiver();
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 1);
    let requests = receiver.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.authority_fence, fixture.operation.lease.op_fence);
    assert_eq!(proof.resources.authority_fence, request.authority_fence);
    assert_eq!(proof.resources.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        proof.resources.receipt.resources,
        fixture.result.receipt.resources
    );
    assert_eq!(
        proof.resources.receipt.conversation_id,
        fixture.result.receipt.conversation_id
    );
    assert!(!proof.resources.receipt.output_stream_id.is_nil());
    assert_pending(&fixture, &original).await;
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &original).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_unknown_effect_retains_both_debts_and_replays_after_reclaim() {
    let mut fixture = PreparedTransferFixture::new().await;
    let original = fixture.command().await;
    let receiver = fixture.receiver();
    receiver.loses_reply.store(true, Ordering::SeqCst);
    assert!(fixture.execute(receiver.clone()).await.is_err());
    assert_pending(&fixture, &original).await;
    let settled = receiver.settled.lock().unwrap().clone().unwrap();
    take_over(&mut fixture).await;
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(proof.resources.receipt, settled.receipt);
    assert!(proof.resources.authority_fence > settled.authority_fence);
    {
        let requests = receiver.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].request, requests[1].request);
        assert_eq!(requests[0].provenance, requests[1].provenance);
    }
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &original).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_create_lost_provider_reply_takes_over_in_both_directions() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::SandboxEventKind;
    use layer2_core::sandbox::store::SandboxEventStore;

    for engine_was_incumbent in [false, true] {
        let mut fixture = PreparedTransferFixture::new().await;
        let first_command = fixture.command().await;
        let receiver = fixture.receiver();
        receiver.loses_reply.store(true, Ordering::SeqCst);
        assert!(matches!(
            fixture
                .execute_with_engine(receiver.clone(), engine_was_incumbent)
                .await,
            Err(PhaseBError::RetryAfter(_)),
        ));
        assert_pending(&fixture, &first_command).await;
        let provider_receipt = receiver.settled.lock().unwrap().clone().unwrap();
        let parent_id = &fixture.parent.id;
        let incumbent = fixture.operation.clone();
        let phases = fixture.store.sandbox_phases("provisioning");
        let mut expired = incumbent.clone();
        expired.lease.lease_until_ms = phases.server_time_ms().await.unwrap() - 1;
        write_create_lease(&fixture, &expired.lease).await;
        let Confirmed::Applied(successor) = phases
            .claim_expired_operation(&expired, "prepared-successor", expired.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("the successor must own the recovered Prepared Create");
        };
        assert_eq!(successor.lease.op_id, incumbent.lease.op_id);
        assert_eq!(successor.lease.op_fence, incumbent.lease.op_fence + 1);
        assert_eq!(
            successor.lease.originating_fence(),
            incumbent.lease.originating_fence()
        );
        assert_eq!(
            successor.lease.deadline_at_ms,
            incumbent.lease.deadline_at_ms
        );
        assert_eq!(successor.quiescence_target, incumbent.quiescence_target);
        assert!(
            fixture
                .store
                .read_executing_create(&incumbent)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(receiver.requests.lock().unwrap().len(), 1);

        fixture.operation = successor;
        let confirmed = fixture
            .execute_with_engine(receiver.clone(), !engine_was_incumbent)
            .await
            .unwrap();
        assert_eq!(
            confirmed.resources.authority_fence,
            fixture.operation.lease.op_fence
        );
        assert_eq!(confirmed.resources.receipt, provider_receipt.receipt);
        {
            let requests = receiver.requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0].request, requests[1].request);
            assert_eq!(requests[0].provenance, requests[1].provenance);
        }
        assert_pending(&fixture, &first_command).await;
        assert_eq!(
            fixture.publish(confirmed).await.unwrap(),
            Confirmed::Applied(())
        );
        assert_published(&fixture, &first_command).await;
        let events = fixture
            .store
            .sandbox_events(parent_id, 0, 200)
            .await
            .unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        to: SandboxStatus::Active,
                        ..
                    },
                ))
                .count(),
            1
        );
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_debts_recover_through_ordinary_worker_when_proof_is_unavailable() {
    let fixture = PreparedTransferFixture::new().await;
    let original = fixture.command().await;
    let receiver = fixture.receiver();
    receiver.loses_reply.store(true, Ordering::SeqCst);
    assert!(fixture.execute(receiver.clone()).await.is_err());
    receiver.refuses_inspection.store(true, Ordering::SeqCst);
    assert!(fixture.execute(receiver.clone()).await.is_err());
    assert_eq!(receiver.requests.lock().unwrap().len(), 1);
    assert_pending(&fixture, &original).await;
    receiver.refuses_inspection.store(false, Ordering::SeqCst);
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 3);
    assert_eq!(receiver.requests.lock().unwrap().len(), 2);
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &original).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_concurrent_first_prompt_publication_does_not_repeat_effects() {
    let fixture = Arc::new(PreparedTransferFixture::with_automatic_title().await);
    let original = fixture.command().await;
    let receiver = fixture.receiver();
    let (resume, run) = pause_effect(&fixture, &receiver).await;
    let title = AgentTitle::new("Owner's title during startup").unwrap();
    assert_eq!(
        fixture
            .store
            .set_user_agent_title(&fixture.agent_id, &title, layer2_core::now_rfc3339())
            .await
            .unwrap(),
        SetAgentTitleOutcome::Set
    );
    assert_pending(&fixture, &original).await;
    resume.send(()).unwrap();
    let proof = run.await.unwrap().unwrap();
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    let command = assert_published(&fixture, &original).await;
    assert_eq!(fixture.command().await, command);
    let ready = fixture
        .store
        .get_agent(&fixture.agent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.title.as_deref(), Some(title.as_str()));
    assert_eq!(receiver.requests.lock().unwrap().len(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_refuses_stale_worker_and_stopped_parent_before_effects() {
    for replace_kind in [false, true] {
        let fixture = PreparedTransferFixture::new().await;
        let original = fixture.command().await;
        let receiver = fixture.receiver();
        let mut successor = fixture.operation.lease.clone();
        if replace_kind {
            successor.op_kind = MajorOpKind::RetireSandbox;
        } else {
            successor.owner_member = "foreign-owner".into();
        }
        write_create_lease(&fixture, &successor).await;
        assert!(fixture.execute(receiver.clone()).await.is_err());
        assert!(receiver.requests.lock().unwrap().is_empty());
        assert_eq!(receiver.inspections.load(Ordering::SeqCst), 0);
        assert_pending(&fixture, &original).await;
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_pair_does_not_publish_after_stop_or_worker_takeover_during_effects() {
    for case in 0..4 {
        let fixture = Arc::new(PreparedTransferFixture::new().await);
        let original = fixture.command().await;
        let receiver = fixture.receiver();
        let (resume, run) = pause_effect(&fixture, &receiver).await;
        let mut changed = fixture.operation.lease.clone();
        match case {
            0 => changed.op_kind = MajorOpKind::RetireSandbox,
            1 => changed.owner_member = "foreign-owner".into(),
            2 => changed.op_fence += 1,
            _ => changed.lease_until_ms = mongodb::bson::DateTime::now().timestamp_millis() - 1,
        }
        write_create_lease(&fixture, &changed).await;
        resume.send(()).unwrap();
        let proof = run.await.unwrap().unwrap();
        assert!(!matches!(
            fixture.publish(proof).await,
            Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
        ));
        assert_pending(&fixture, &original).await;
        assert_eq!(receiver.requests.lock().unwrap().len(), 1);
        assert!(receiver.settled.lock().unwrap().is_some());
        fixture.database.clone().drop().await.unwrap();
    }
}
