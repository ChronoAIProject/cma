use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{
    expire_custody_for_takeover, scoped_receiver, ReceiverBackend, ReceiverEffect,
};
use super::*;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::{AgentTitle, AgentTitleStore, SetAgentTitleOutcome};
use mongodb::bson::{doc, Document};

async fn ready_fixture() -> (RetainedConnectionFixture, Agent, Arc<ReceiverBackend>) {
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture
        .ready_without_local_route("staged-publication")
        .await;
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    (fixture, ready, receiver)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn delayed_attach_reply_preserves_the_current_recording_and_input() {
    use futures_util::FutureExt as _;
    use layer3_adapter::{ContentBlock, PromptIdentity};

    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let runtime_target = AgentRuntimeTarget {
        agent_id: target.agent_id.clone(),
        conversation_id: target.conversation_id.clone(),
        runtime_generation: target.runtime_generation,
    };
    let fence = fixture.settled_fence(&ready.id).await;
    harness.backend.record_receiver_observations();
    let (entered, release) = receiver.pause_attach_reply();
    let earlier = fixture.reconcile();
    tokio::pin!(earlier);
    tokio::select! {
        result = &mut earlier => panic!("Attach completed before the provider reply barrier: {result:?}"),
        reached = tokio::time::timeout(Duration::from_secs(5), entered.notified()) => reached.unwrap(),
    }
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.published_attachment(&target).is_none());
    assert!(
        harness
            .registry
            .lock_verified_attachment(&ready.id)
            .now_or_never()
            .is_none(),
        "verified Attach must retain its lock after the provider installs the transport"
    );

    let later = fixture.reconcile();
    tokio::pin!(later);
    assert!(
        tokio::time::timeout(Duration::from_millis(250), &mut later)
            .await
            .is_err(),
        "a later same-owner reconciliation must wait for the first publication"
    );
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    release.notify_one();
    let (installed, reused) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(&mut earlier, &mut later)
    })
    .await
    .unwrap();
    assert_eq!(installed.unwrap(), 1);
    assert_eq!(reused.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    let first = harness
        .registry
        .published_attachment(&target)
        .unwrap()
        .identity();
    let first_input = AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &runtime_target)
        .await
        .unwrap()
        .input;
    let prompt = |sequence, text: &str| ConversationInput::RecoverablePrompt {
        content: vec![ContentBlock::from(text)],
        prompt_id: PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            sequence,
        ),
    };
    first_input
        .send(prompt(1, "fixture input from overlapping Attach"))
        .await
        .unwrap();
    let accepted = harness.backend.prompt_acceptances();
    let [initial] = accepted.as_slice() else {
        panic!("expected one prompt accepted by the overlapping Attach");
    };
    assert_eq!(initial.handle, harness.runtime);
    assert_eq!(initial.slot, AgentSlot::new(ready.id.as_str()));
    assert_eq!(initial.authority_fence, fence);
    assert_eq!(
        initial.prompt_id,
        PromptIdentity::new(&target.conversation_id, target.runtime_generation, 1)
    );
    assert!(
        matches!(initial.content.as_slice(), [ContentBlock::Text(text)] if text.text == "fixture input from overlapping Attach")
    );

    harness.registry.connection_ended(first.clone()).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let replacement = harness
        .registry
        .published_attachment(&target)
        .unwrap()
        .identity();
    assert_eq!(replacement.authority_fence, first.authority_fence);
    assert_eq!(replacement.runtime_generation, first.runtime_generation);
    assert_eq!(replacement.conversation_id, first.conversation_id);
    assert_ne!(replacement.nonce, first.nonce);
    harness.registry.connection_ended(first).await;
    assert_eq!(
        harness
            .registry
            .published_attachment(&target)
            .unwrap()
            .identity(),
        replacement
    );

    assert!(first_input
        .send(prompt(2, "fixture stale input"))
        .await
        .is_err());
    let current_input = AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &runtime_target)
        .await
        .unwrap()
        .input;
    current_input
        .send(prompt(3, "fixture input after reattach"))
        .await
        .unwrap();
    let accepted = harness.backend.prompt_acceptances();
    let [retained, accepted] = accepted.as_slice() else {
        panic!("expected two accepted prompts")
    };
    assert_eq!(retained.handle, initial.handle);
    assert_eq!(retained.slot, initial.slot);
    assert_eq!(retained.authority_fence, initial.authority_fence);
    assert_eq!(retained.conversation_id, initial.conversation_id);
    assert_eq!(retained.prompt_id, initial.prompt_id);
    assert!(
        matches!(retained.content.as_slice(), [ContentBlock::Text(text)] if text.text == "fixture input from overlapping Attach")
    );
    assert_eq!(accepted.handle, harness.runtime);
    assert_eq!(accepted.slot, AgentSlot::new(ready.id.as_str()));
    assert_eq!(accepted.authority_fence, fence);
    assert_eq!(
        accepted.prompt_id,
        PromptIdentity::new(&target.conversation_id, target.runtime_generation, 3)
    );
    assert!(
        matches!(accepted.content.as_slice(), [ContentBlock::Text(text)] if text.text == "fixture input after reattach")
    );
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 3);
    assert_eq!(harness.stored(&ready.id).await, ready);
    assert_eq!(fixture.settled_fence(&ready.id).await, fence);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn eof_before_publication_commit_keeps_recovery_durable() {
    let (mut scope, receiver) = scoped_receiver().await;
    let probe = Arc::new(ConnectionLossProbe::default());
    scope.harness.registry = Arc::new(LiveAgentRegistry::default());
    assert!(scope
        .harness
        .registry
        .install_connection_loss_handler(probe.clone()));
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture.ready("staged-publication").await;
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    let fence = fixture.settled_fence(&ready.id).await;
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
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.published_target_is_attached(&target));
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
    assert_eq!(receiver.count(ReceiverEffect::Attach), 3);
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
        let title = AgentTitle::new("updated while reconnecting").unwrap();
        let at = rfc3339_at(SystemTime::now() + Duration::from_secs(5));
        assert_eq!(
            harness
                .store
                .set_user_agent_title(&ready.id, &title, at.clone())
                .await
                .unwrap(),
            SetAgentTitleOutcome::Set
        );
        let changed = harness.stored(&ready.id).await;
        assert_eq!(changed.title.as_deref(), Some(title.as_str()));
        assert_eq!(changed.updated_at, at);
        assert_eq!(changed.revision, ready.revision + 1);
        release.notify_one();
        changed
    });
    assert_eq!(attached.unwrap(), 1);
    assert_eq!(harness.stored(&ready.id).await, confirmed);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.published_target_is_attached(&target));
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn initial_publication_uses_the_opened_stream_and_reconnects_after_loss() {
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture.ready("staged-publication").await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let original = harness.registry.published_attachment(&target).unwrap();
    harness.registry.connection_ended(original.identity()).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.published_target_is_attached(&target));
    assert_eq!(
        harness.stored(&ready.id).await.conversation,
        ready.conversation
    );
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_receiver_reconnect_failure_leaves_ready_unpublished() {
    use super::startup_failure_tests::pending_startup_command;

    let (scope, receiver) = scoped_receiver().await;
    let (agent, _) = pending_startup_command(&scope, "startup-staging-failed").await;
    let candidate = scope.candidate(&agent.id).await;
    receiver.refuse(
        ReceiverEffect::Attach,
        layer3_adapter::AdapterError::Unavailable("fixture receiver disconnected".into()),
    );
    let _ = scope.try_run(&candidate).await;
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let row = scope.row(&agent.id).await;
    assert_eq!(row.get_str("status").unwrap(), "starting");
    assert!(!row.contains_key("startup_ready_receipt"));
    scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_custody_lost_during_receiver_staging_prevents_ready_publication() {
    use super::startup_failure_tests::pending_startup_command;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let scope = &fixture.scope;
    let harness = &scope.harness;
    harness.backend.record_receiver_observations();
    let (agent, _) = pending_startup_command(scope, "startup-staging-custody-loss").await;
    let candidate = scope.candidate(&agent.id).await;
    let commands = scope.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": agent.id.as_str(), "status": "pending_startup"};
    let command = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let (entered, release) = receiver.pause_attach_reply();
    let startup = scope.try_run(&candidate);
    tokio::pin!(startup);
    let target = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            result = &mut startup => panic!("startup completed before the Attach reply: {result:?}"),
            () = entered.notified() => {}
        }
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        let target = LiveAgentTarget {
            agent_id: agent.id.clone(),
            conversation_id: snapshot.agents[&AgentSlot::new(agent.id.as_str())].to_string(),
            runtime_generation: 1,
        };
        assert!(harness.registry.published_attachment(&target).is_none());

        let owner = scope.coordinator.local(&agent.id).await.unwrap();
        let lease = scope.lease(&agent.id).await;
        expire_custody_for_takeover(scope, &agent, &lease).await;
        scope
            .coordinator
            .renew_tracked_lifecycle_leases()
            .await
            .unwrap();
        assert!(owner.is_current(), "only the numbered operation lost custody");
        assert_eq!(startup.await.unwrap(), ScheduleOutcome::Idle);
        assert!(
            mongodb::bson::DateTime::now().timestamp_millis() < lease.lease_until_ms,
            "the worker must observe withdrawal before the original lease timer expires"
        );
        release.notify_one();
        target
    })
    .await
    .expect("the worker must decline Ready publication after custody is withdrawn");

    let stored = harness.stored(&agent.id).await;
    assert_eq!(stored.status, AgentStatus::Starting);
    assert!(stored.conversation.conversation_id.is_none());
    assert!(!scope
        .row(&agent.id)
        .await
        .contains_key("startup_ready_receipt"));
    assert_eq!(
        commands.find_one(command_filter).await.unwrap(),
        Some(command)
    );
    let events = harness
        .store
        .sandbox_events(&agent.sandbox_id, 0, 40)
        .await
        .unwrap();
    assert!(!events.iter().any(|event| matches!(
        &event.kind,
        layer2_core::sandbox::SandboxEventKind::AgentStatusChanged {
            agent_id, from: AgentStatus::Starting, to: AgentStatus::Ready,
        } if agent_id == &agent.id
    )));
    assert!(!harness.registry.target_is_staged(&target));
    assert!(harness.registry.published_attachment(&target).is_none());
    assert!(harness.backend.prompt_acceptances().is_empty());
    assert_eq!(scope.attachments.0.load(Ordering::SeqCst), 0);
    scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_staged_stream_reconnects_before_publication() {
    let (fixture, ready, receiver) = ready_fixture().await;
    let harness = &fixture.scope.harness;
    let target = Harness::target(&ready);
    assert!(!harness.registry.target_is_staged(&target));
    assert!(!harness.registry.published_target_is_attached(&target));
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert!(harness.registry.published_target_is_attached(&target));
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
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert!(!harness.registry.published_target_is_attached(&target));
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
    assert!(registry.staged_attachment(&target, 2).is_err());
    assert!(registry
        .staged_attachment(
            &LiveAgentTarget {
                conversation_id: "different".into(),
                ..target.clone()
            },
            4
        )
        .is_err());
    let promoted = registry.staged_attachment(&target, 5).unwrap().unwrap();
    assert_eq!(promoted.identity().nonce, original.identity().nonce);
    registry.publish_and_activate(&promoted).unwrap();
    assert!(registry.staged_attachment(&target, 6).unwrap().is_none());
    assert!(registry.publish_and_activate(&original).is_err());
    drop(sender);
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
    assert!(!registry.published_target_is_attached(&target));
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
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    let attached = harness.registry.published_attachment(&target).unwrap();
    assert_ne!(attached.identity().nonce, staged.identity().nonce);
    assert!(harness.registry.target_is_attached(&target));
    assert!(harness.registry.has_published_entry(&ready.id));
    fixture.scope.database.drop().await.unwrap();
}
