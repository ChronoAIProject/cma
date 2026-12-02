use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{scoped_receiver, ReceiverBackend, ReceiverEffect};
use super::*;
use layer2_core::agent_ownership::AgentPlacementTarget;
use mongodb::bson::{doc, Document};

async fn ready_fixture() -> (RetainedConnectionFixture, Agent, Arc<ReceiverBackend>) {
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture.ready("staged-publication").await;
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
    (fixture, ready, receiver)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn eof_before_publication_commit_keeps_recovery_durable() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let fence = fixture.settled_fence(&ready.id).await;
    let probe = Arc::new(ConnectionLossProbe::default());
    assert!(harness
        .registry
        .install_connection_loss_handler(probe.clone()));
    let owner = fixture
        .scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let (input, updates, sender) = channels();
    let staged = owner
        .run(async {
            harness
                .registry
                .attach(
                    ready.id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    fence,
                    ready.capabilities.clone(),
                    input,
                    updates,
                    Arc::new(NoopRecorder),
                )
                .unwrap()
        })
        .await
        .unwrap();
    drop(sender);
    owner
        .run(async { harness.registry.publish_and_activate(&staged) })
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while probe.seen.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(*probe.seen.lock().unwrap(), [staged.identity()]);
    assert!(!harness.registry.target_is_attached(&target));
    assert_eq!(harness.stored(&ready.id).await, ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(fixture.settled_fence(&ready.id).await, fence);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert!(harness.registry.target_is_attached(&target));
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completed_publication_loss_cannot_reschedule_a_newer_connection() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let fence = fixture.settled_fence(&ready.id).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let old = harness.registry.published_attachment(&target).unwrap();
    harness.registry.connection_ended(old.identity()).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let replacement = harness.registry.published_attachment(&target).unwrap();
    assert_ne!(replacement.identity().nonce, old.identity().nonce);
    harness.registry.recover_lost_publication(&old).await;
    harness.registry.connection_ended(old.identity()).await;
    assert_eq!(
        harness.registry.published_attachment(&target),
        Some(replacement)
    );
    assert_eq!(harness.stored(&ready.id).await, ready);
    assert_eq!(fixture.settled_fence(&ready.id).await, fence);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn publication_after_durable_update_does_not_backdate_or_retry_the_connection() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let (entered, release) = receiver.pause_attach();
    let (attached, confirmed) = tokio::join!(fixture.reconcile(), async {
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .unwrap();
        let mut changed = ready.clone();
        changed.title = Some("updated while reconnecting".into());
        changed.updated_at = rfc3339_at(SystemTime::now() + Duration::from_secs(5));
        changed.revision += 1;
        harness
            .store
            .save_agent(ready.revision, changed.clone())
            .await
            .unwrap();
        release.notify_one();
        changed
    });
    assert_eq!(attached.unwrap(), 1);
    assert_eq!(harness.stored(&ready.id).await, confirmed);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert!(harness.registry.target_is_attached(&target));
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn initial_publication_uses_the_opened_stream_and_reconnects_after_loss() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let original = harness.registry.published_attachment(&target).unwrap();
    harness.registry.connection_ended(original.identity()).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.target_is_attached(&target));
    assert_eq!(
        harness.stored(&ready.id).await.conversation,
        ready.conversation
    );
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_staged_stream_reconnects_before_publication() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    assert!(!harness.registry.target_is_staged(&target));
    assert!(!harness.registry.target_is_attached(&target));
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert!(harness.registry.target_is_attached(&target));
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn staged_stream_does_not_bypass_durable_open_receipt() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let agents = fixture.scope.database.collection::<Document>("agents");
    let updated = agents
        .update_one(
            doc! {"_id": ready.id.as_str(), "runtime_attachment": {"$exists": true}},
            doc! {"$unset": {"runtime_attachment": ""}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
    assert!(!harness.registry.target_is_attached(&target));
    assert_eq!(harness.stored(&ready.id).await, ready);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
async fn promoted_staged_stream_reports_eof_with_its_publication_authority() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let probe = Arc::new(ConnectionLossProbe::default());
    registry.install_connection_loss_handler(probe.clone());
    let id = AgentId::generate();
    let (input, updates, sender) = channels();
    let original = registry
        .attach(
            id.clone(),
            "retained".into(),
            7,
            3,
            RuntimeCapabilities::default(),
            input,
            updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    let target = LiveAgentTarget {
        agent_id: id,
        conversation_id: "retained".into(),
        runtime_generation: 7,
    };
    for (conversation, fence, error) in [
        ("retained", 2, LiveAgentRegistryError::StaleGeneration),
        ("different", 4, LiveAgentRegistryError::ConversationMismatch),
    ] {
        let (input, updates, _sender) = channels();
        assert_eq!(
            registry
                .attach(
                    target.agent_id.clone(),
                    conversation.into(),
                    target.runtime_generation,
                    fence,
                    RuntimeCapabilities::default(),
                    input,
                    updates,
                    Arc::new(NoopRecorder),
                )
                .unwrap_err(),
            error
        );
        assert!(registry.target_is_staged(&target));
        assert!(!registry.target_is_attached(&target));
    }
    let (input, updates, promoted_sender) = channels();
    let promoted = registry
        .attach(
            target.agent_id.clone(),
            target.conversation_id.clone(),
            target.runtime_generation,
            5,
            RuntimeCapabilities::default(),
            input,
            updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    assert_ne!(promoted.identity().nonce, original.identity().nonce);
    assert_eq!(promoted.identity().authority_fence, 5);
    assert!(!registry.target_is_attached(&target));
    assert!(registry.publish_and_activate(&original).is_err());
    registry.publish_and_activate(&promoted).unwrap();
    assert!(!registry.target_is_staged(&target));
    assert!(registry.target_is_attached(&target));
    drop(sender);
    assert!(probe.seen.lock().unwrap().is_empty());
    drop(promoted_sender);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if !probe.seen.lock().unwrap().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("promoted stream EOF must be observed");
    assert_eq!(*probe.seen.lock().unwrap(), vec![promoted.identity()]);
    assert!(!registry.target_is_attached(&target));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn target_is_attached_ignores_unpublished_staged_entries_so_reconcile_recovers() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let fence = fixture.settled_fence(&ready.id).await;
    let authority = fixture
        .scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let (input, updates, _sender) = channels();
    let staged = authority
        .run(async {
            harness
                .registry
                .attach(
                    ready.id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    fence,
                    ready.capabilities.clone(),
                    input,
                    updates,
                    Arc::new(NoopRecorder),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert!(harness.registry.target_is_staged(&target));
    assert!(!harness.registry.target_is_attached(&target));
    assert!(!harness.registry.has_published_entry(&ready.id));
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let attached = harness.registry.published_attachment(&target).unwrap();
    assert_ne!(attached.identity().nonce, staged.identity().nonce);
    assert!(harness.registry.target_is_attached(&target));
    assert!(harness.registry.has_published_entry(&ready.id));
    fixture.scope.database.drop().await.unwrap();
}
