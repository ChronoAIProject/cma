use super::*;

#[tokio::test]
async fn exact_stream_eof_removes_the_route_and_reports_complete_ownership() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let probe = Arc::new(ConnectionLossProbe::default());
    assert!(registry.install_connection_loss_handler(probe.clone()));
    let id = AgentId::generate();
    let (input, updates, sender) = channels();
    let attachment = registry
        .attach(
            id.clone(),
            "conversation-eof".into(),
            3,
            9,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    let identity = attachment.identity();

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
    .expect("EOF callback completed");

    assert_eq!(*probe.seen.lock().unwrap(), vec![identity]);
    let (stale_input, stale_updates, _stale_sender) = channels();
    assert_eq!(
        registry
            .attach(
                id.clone(),
                "conversation-eof".into(),
                3,
                9,
                RuntimeCapabilities::default(),
                stale_input,
                stale_updates,
                Arc::new(NoopRecorder),
            )
            .unwrap_err(),
        LiveAgentRegistryError::StaleGeneration
    );
    assert!(registry
        .resolve(&LiveAgentTarget {
            agent_id: id,
            conversation_id: "conversation-eof".into(),
            runtime_generation: 3,
        })
        .is_none());
}

#[tokio::test]
async fn stale_eof_cannot_remove_or_recover_a_replacement_route() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let probe = Arc::new(ConnectionLossProbe::default());
    assert!(registry.install_connection_loss_handler(probe.clone()));
    let id = AgentId::generate();
    let (old_input, old_updates, old_sender) = channels();
    let old = registry
        .attach(
            id.clone(),
            "conversation-stable".into(),
            4,
            20,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            old_input,
            old_updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&old).unwrap();
    let stale_identity = old.identity();
    let (new_input, new_updates, _new_sender) = channels();
    let replacement = registry
        .attach(
            id.clone(),
            "conversation-stable".into(),
            4,
            21,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            new_input,
            new_updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();

    drop(old_sender);
    let target = LiveAgentTarget {
        agent_id: id.clone(),
        conversation_id: "conversation-stable".into(),
        runtime_generation: 4,
    };
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if registry.resolve(&target).is_none() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("stale route observed EOF");
    assert!(probe.seen.lock().unwrap().is_empty());
    registry.publish_and_activate(&replacement).unwrap();
    registry.connection_ended(stale_identity).await;

    assert!(probe.seen.lock().unwrap().is_empty());
    assert!(registry
        .resolve(&LiveAgentTarget {
            agent_id: id,
            ..target
        })
        .is_some());
}

#[tokio::test]
async fn durable_eof_schedules_and_republishes_the_same_conversation() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("eof-recovery", vec![]).await;
    let ready = harness.drive_ready(&admitted.id).await;
    let target = Harness::target(&ready);
    let attachment = harness
        .registry
        .attachment(&target, ready.work.next_fence - 1)
        .unwrap()
        .unwrap();

    harness
        .registry
        .connection_ended(attachment.identity())
        .await;
    let scheduled = harness.stored(&ready.id).await;
    assert_eq!(scheduled.status, AgentStatus::Ready);
    assert_eq!(scheduled.work.step, AgentWorkStep::PublishConnection);
    assert_eq!(scheduled.conversation, ready.conversation);

    assert!(harness
        .worker
        .run_one(&ready.id, SystemTime::now() + Duration::from_secs(1))
        .await
        .unwrap());
    let recovered = harness.stored(&ready.id).await;
    assert_eq!(recovered.work.step, AgentWorkStep::None);
    assert_eq!(
        recovered.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert!(harness.registry.resolve(&target).is_some());
}

#[tokio::test]
async fn restart_reconciles_ready_working_and_waiting_approval_agents() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let admitted = harness.admit(status.name(), vec![]).await;
        let mut agent = harness.drive_ready(&admitted.id).await;
        let target = Harness::target(&agent);
        harness.registry.fence(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.work.next_fence - 1,
        );
        if status != AgentStatus::Ready {
            let expected = agent.revision;
            agent.status = status;
            agent.conversation.active_turn = Some(41);
            agent.revision += 1;
            harness
                .store
                .save_agent(expected, agent.clone())
                .await
                .unwrap();
        }

        assert_eq!(
            harness
                .worker
                .reconcile_connections(harness.now)
                .await
                .unwrap(),
            1
        );
        let scheduled = harness.stored(&agent.id).await;
        assert_eq!(scheduled.status, status);
        assert_eq!(scheduled.work.step, AgentWorkStep::PublishConnection);
        assert_eq!(
            scheduled.conversation.active_turn,
            agent.conversation.active_turn
        );
        harness.run(&agent.id, harness.now).await;
        let recovered = harness.stored(&agent.id).await;
        assert_eq!(recovered.status, status);
        assert_eq!(recovered.work.step, AgentWorkStep::None);
        assert_eq!(
            recovered.conversation.active_turn,
            agent.conversation.active_turn
        );
        assert!(harness.registry.resolve(&target).is_some());
    }
}

pub(super) async fn c3e_recovery_reuses_admitted_key_after_lost_commit() {
    super::first_message_publication_tests::ready_commit_reply_loss(true).await;
}

pub(super) async fn c3e_parked_observation_cannot_publish_over_successor() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::sandbox::store::{
        AgentConnectionRecoveryCandidate, AgentConnectionRecoveryOutcome, AgentControlStore,
        AgentControlTarget, AgentStopRequest, AgentWorkerStore,
    };
    use layer3_adapter::owner_protocol::{OwnershipFailure, OwnershipPhase};
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::new(client.clone()).await;
    let agent = fixture
        .harness
        .admit_with_first_message("park-preempted", Vec::new(), Some("Run only if current"))
        .await;
    fixture.run_startup(&agent.id).await;
    let ready = fixture.harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let original_command = fixture.command(&agent).await.unwrap();
    let authority = fixture
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    let store = crate::store::MongoSandboxStore::open(&client, fixture.database.name())
        .await
        .unwrap()
        .enable_agent_ownership(authority.token.instance_id.clone())
        .await
        .unwrap()
        .with_agent_inspection_parking(true);
    let now = SystemTime::now();
    let recovery = AgentConnectionRecoveryCandidate::from_agent(&ready)
        .unwrap()
        .restart_request(rfc3339_at(now));
    assert_eq!(
        store
            .schedule_agent_connection_recovery(recovery)
            .await
            .unwrap(),
        AgentConnectionRecoveryOutcome::Scheduled
    );
    let claimed = authority
        .run(store.claim_agent_work(
            &agent.id,
            &authority.token.instance_id,
            rfc3339_at(now + Duration::from_secs(1)),
            rfc3339_at(now + Duration::from_secs(30)),
        ))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let binding = sandbox.runtime.as_ref().unwrap();
    let refusal = OwnershipFailure::http(OwnershipPhase::Challenge, 403);
    assert!(store
        .park_agent_inspection(&authority.token, &claimed, binding, refusal)
        .await
        .unwrap());
    assert!(store.agent_inspection_parked(&agent.id).await.unwrap());

    let parked = store.get_agent(&agent.id).await.unwrap().unwrap();
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&parked),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap();
    let agents = fixture.database.collection::<Document>("agents");
    let row = doc! {"_id": agent.id.as_str()};
    let successor = agents.find_one(row.clone()).await.unwrap().unwrap();

    assert!(authority
        .run(store.confirm_agent_inspection(&claimed, binding))
        .await
        .map_or(true, |result| result.is_err()));
    assert!(!store
        .park_agent_inspection(&authority.token, &claimed, binding, refusal)
        .await
        .unwrap());
    assert_eq!(agents.find_one(row).await.unwrap().unwrap(), successor);
    assert_eq!(
        fixture.command(&agent).await.unwrap().get("_id"),
        original_command.get("_id")
    );
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
    fixture.database.drop().await.unwrap();
}
