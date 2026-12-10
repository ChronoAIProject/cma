use super::*;
use crate::store::adoption_probe::{self, Boundary};
use layer2_core::sandbox::store::{AgentLogPublicationIdentity, WorktreeStore};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn publication_lease_expiry_allows_replacement_only_after_abort_and_gate_reopen() {
    let fixture = Fixture::with_adoption(None, true).await;
    let full = initialize_ready(&fixture).await;
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 0, true).await;
    let store = fixture.store.clone();
    let now = SystemTime::now();
    let expires = now + Duration::from_secs(60);
    let claimed = store
        .claim_agent_work(
            &full.id,
            "open-worker",
            rfc3339_at(now),
            rfc3339_at(expires),
        )
        .await
        .unwrap()
        .unwrap();
    let mut parents = fixture.context.publication_parents();
    parents.worktree_revision = store
        .get_worktree(&full.worktree_id)
        .await
        .unwrap()
        .unwrap()
        .revision;
    let original = ready_proposal(&fixture, &claimed, now);
    let barrier = adoption_probe::arm(&fixture.name, Boundary::BeforeCommit);
    let attempted = tokio::spawn({
        let store = store.clone();
        let proposal = original.clone();
        async move { store.commit_agent_connection_work(proposal, parents).await }
    });
    tokio::time::timeout(Duration::from_secs(58), barrier.reached.notified())
        .await
        .unwrap();
    let off = MongoSandboxStore::open(&fixture.client, &fixture.name)
        .await
        .unwrap();
    let on = off.clone().with_segment_adoption_enabled(true);
    assert!(replacement_claim(&on, &full).await.is_none());
    tokio::time::sleep(
        expires
            .duration_since(SystemTime::now())
            .unwrap_or_default()
            + Duration::from_secs(1),
    )
    .await;
    barrier.resume.notify_one();
    assert!(attempted.await.unwrap().is_err());
    assert_eq!(current(&fixture).await, claimed);
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 1, false).await;
    assert!(replacement_claim(&off, &full).await.is_none());
    assert!(replacement_claim(&on, &full).await.is_none());
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 2, true).await;
    let replacement = replacement_claim(&on, &full).await.unwrap();
    assert!(replacement.work.lease.as_ref().unwrap().fence > original.fence);
    assert!(on
        .commit_agent_connection_work(original, parents)
        .await
        .is_err());
    // The registered worker's original operation and first input still bind
    // this storage proposal. Only its claim authority and timestamp change.
    let next = ready_proposal(&fixture, &replacement, SystemTime::now());
    on.commit_agent_connection_work(next, parents)
        .await
        .unwrap();
    check_publication(&fixture, &full, 2).await;
    assert_eq!(
        fixture
            .client
            .database(&fixture.name)
            .collection::<Document>("agent_log_publications")
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    fixture.cleanup().await;
}

async fn replacement_claim(store: &MongoSandboxStore, agent: &Agent) -> Option<Agent> {
    let now = SystemTime::now();
    store
        .claim_agent_work(
            &agent.id,
            "open-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(300)),
        )
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn restarted_ready_replay_requires_original_sandbox_event_after_later_writes() {
    let fixture = Fixture::with_adoption(None, true).await;
    let original = initialize_ready(&fixture).await;
    adoption_policy(
        &fixture.client,
        &fixture.name,
        original.id.as_str(),
        0,
        true,
    )
    .await;
    let claimed = replacement_claim(&fixture.store, &original).await.unwrap();
    let proposal = ready_proposal(&fixture, &claimed, SystemTime::now());
    let parents = fixture.context.publication_parents();
    fixture
        .store
        .commit_agent_connection_work(proposal.clone(), parents)
        .await
        .unwrap();
    check_publication(&fixture, &claimed, 2).await;
    adoption_policy(
        &fixture.client,
        &fixture.name,
        claimed.id.as_str(),
        1,
        false,
    )
    .await;
    let reopened = MongoSandboxStore::open(&fixture.client, &fixture.name)
        .await
        .unwrap();
    reopened
        .append_agent_log_keyed(
            &claimed.id,
            &AgentLogPublicationIdentity {
                key: "after-original-ready".into(),
                fingerprint: [2; 32],
                appended_at: rfc3339_at(SystemTime::now()),
            },
            AgentLogKind::ConversationGap { frames: 1 },
        )
        .await
        .unwrap();
    reopened
        .commit_agent_connection_work(proposal.clone(), parents)
        .await
        .unwrap();
    let db = fixture.client.database(&fixture.name);
    let witness = db
        .collection::<Document>("agents")
        .find_one(doc! {"_id":claimed.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let seq = witness
        .get_document("pending_worker_log_adoption_v1")
        .unwrap()
        .get_i64("sandbox_event_seq")
        .unwrap();
    let events = db.collection::<Document>("sandbox_events");
    let filter = doc! {"sandbox_id":claimed.sandbox_id.as_str(), "seq":seq};
    let row = events.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(events.delete_one(filter).await.unwrap().deleted_count, 1);
    assert!(reopened
        .commit_agent_connection_work(proposal.clone(), parents)
        .await
        .is_err());
    let mut changed = row;
    changed
        .get_document_mut("record")
        .unwrap()
        .insert("appended_at", "2026-09-05T00:03:00Z");
    events.insert_one(changed).await.unwrap();
    assert!(reopened
        .commit_agent_connection_work(proposal, parents)
        .await
        .is_err());
    fixture.cleanup().await;
}

pub(super) async fn refuse_foreign_retained_output() {
    use layer2_core::sandbox::store::AgentConversationStore as _;
    use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = ScopedStartupFixture::with_segment_adoption(client.clone(), true).await;
    let agent = fixture.admit("foreign-retained-output", None).await;
    assert_eq!(
        fixture.run_startup(&agent.id).await,
        ScheduleOutcome::Completed
    );
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    fill_count_boundary(&fixture.database, &ready).await;
    adoption_policy(&client, fixture.database.name(), ready.id.as_str(), 0, true).await;
    let before = fixture.stored(&ready.id).await;
    assert_eq!(before.conversation.last_seq, 10_000);
    adoption_races::assert_no_publication(&fixture.database, &ready.id).await;
    let store = fixture.store();
    let authority = fixture.authority(&ready).await;
    let witness = store
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .unwrap();
    fixture.detach(&authority);
    let target = LiveAgentTarget {
        agent_id: ready.id.clone(),
        conversation_id: witness.attachment.conversation_id,
        runtime_generation: witness.attachment.conversation_generation,
    };
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(fixture.coordinator.clone());
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(store.clone()));
    let stream = witness.attachment.stream_id.map_or_else(
        || "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
        |id| id.to_string(),
    );
    let source = |cursor, conversation_id| RuntimeOutputSource {
        stream_id: stream.clone(),
        cursor,
        native_conversation_id: conversation_id,
        payload_sha256: format!("{cursor:064x}"),
    };
    let (updates, input) = tokio::sync::mpsc::channel(1);
    let (ack, mut received_ack) = tokio::sync::mpsc::channel(1);
    let checkpoint = authority
        .run(async {
            let mut recovery = registry
                .begin_recovery(
                    &target,
                    witness.attachment.authority_fence,
                    ready.capabilities.clone(),
                    input,
                    recorder,
                )
                .unwrap();
            let accepted = source(1, target.conversation_id.clone());
            updates
                .send(ConversationUpdate::RuntimeOutput {
                    receipt: RuntimeOutputReceipt::new(accepted.clone(), ack.clone()),
                    update: None,
                })
                .await
                .unwrap();
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(10), received_ack.recv())
                    .await
                    .expect("the recorder must acknowledge the retained conversation"),
                Some(accepted.clone()),
            );
            let checkpoint = store.agent_message_checkpoint(&ready.id).await.unwrap();
            assert_eq!(
                checkpoint.as_ref().and_then(|value| value.output.as_ref()),
                Some(&accepted),
            );
            updates
                .send(ConversationUpdate::RuntimeOutput {
                    receipt: RuntimeOutputReceipt::new(
                        source(2, "different-synthetic-conversation".into()),
                        ack,
                    ),
                    update: None,
                })
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(10), recovery.stopped())
                .await
                .expect("the live recorder must reject the foreign output");
            drop(updates);
            assert!(received_ack.try_recv().is_err());
            assert!(!registry.target_is_attached(&target));
            checkpoint
        })
        .await
        .unwrap();
    assert_eq!(fixture.stored(&ready.id).await, before);
    assert_eq!(
        store.agent_message_checkpoint(&ready.id).await.unwrap(),
        checkpoint
    );
    adoption_races::assert_no_publication(&fixture.database, &ready.id).await;
    fixture.database.drop().await.unwrap();
}
