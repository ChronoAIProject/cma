use super::cross_interface_tests::{authenticated, read, Route};
use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
};
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, AgentResponseStatus};
use layer2_core::sandbox::store::AgentLogPublicationIdentity;
use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use layer3_adapter::{AgentOpenRequest, ConversationId};
use tower::ServiceExt;

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://loopback.fixture".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 8,
    }
}

/// Start the Agent through the scoped worker path under this case's owner.
fn scope_startup(harness: &mut Harness, owner: &Arc<OwnershipCoordinator>) {
    let mut config = AgentWorkerConfig::new(owner.instance_id.clone(), DEPLOYMENT_ID)
        .with_ownership(Some(owner.clone()));
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    config.open_timeout = Duration::from_secs(2);
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        config,
    );
    super::super::startup_scheduling_tests::install_memory_startup(
        &harness.worker,
        harness.store.clone(),
    );
}

#[tokio::test]
async fn claimed_response_recovers_missing_receiver_after_owner_handoff_once() {
    let owners = Arc::new(MemoryOwnershipStore::default());
    let old = OwnershipCoordinator::register(owners.clone(), member("first-manager"))
        .await
        .unwrap();
    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let admitted_agent = harness.admit("receiver-handoff", vec![]).await;
    owners.set_parent(admitted_agent.id.clone(), admitted_agent.sandbox_id.clone());
    harness.registry.install_ownership(old.clone());
    scope_startup(&mut harness, &old);
    let first_owner = old.acquire(&admitted_agent.id).await.unwrap().unwrap();
    let agent = first_owner
        .run(harness.drive_ready(&admitted_agent.id))
        .await
        .unwrap();
    let next = OwnershipCoordinator::register(owners, member("next-manager"))
        .await
        .unwrap();
    let successor_store = harness.store.clone();
    exercise(
        harness,
        agent,
        &old,
        &first_owner,
        next,
        successor_store,
        None,
    )
    .await;
}

#[tokio::test]
async fn queued_message_recovers_closed_writer_without_binding_twice() {
    use layer2_core::sandbox::agent_io::AgentCommandStore;

    let owners = Arc::new(MemoryOwnershipStore::default());
    let coordinator =
        OwnershipCoordinator::register(owners.clone(), member("closed-writer-manager"))
            .await
            .unwrap();
    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let admitted_agent = harness.admit("closed-writer", vec![]).await;
    owners.set_parent(admitted_agent.id.clone(), admitted_agent.sandbox_id.clone());
    harness.registry.install_ownership(coordinator.clone());
    scope_startup(&mut harness, &coordinator);
    let owner = coordinator
        .acquire(&admitted_agent.id)
        .await
        .unwrap()
        .unwrap();
    let agent = owner
        .run(harness.drive_ready(&admitted_agent.id))
        .await
        .unwrap();
    let target = Harness::target(&agent);
    let writer = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::Unavailable("closed writer fixture".into()))
    });
    harness.registry.detach_owner(&owner.token);
    let _updates_open = owner
        .run(async { harness.replace_input(&agent, agent.operation_fence(), writer.clone()) })
        .await
        .unwrap();
    assert!(harness.registry.target_is_attached(&target));
    assert!(writer.send(ConversationInput::Cancel).await.is_err());
    tokio::time::timeout(Duration::from_secs(1), async {
        while !writer.is_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let probe = runtime_tests::RuntimeProbe::gated();
    let (router, worker) = conversation_router_with_probe(
        &harness,
        Some(probe.clone()),
        "closed-writer-command-worker",
    )
    .await;
    let worker = worker.with_ownership(Some(coordinator.clone()));
    let router = authenticated(router, &harness);
    let request = Route::ResponsesV2.request(&agent.id, "Service access was updated");
    let pending = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
    let command = admitted(&harness).await;
    let id = &command.receipt.envelope.command_id;

    worker.run_scheduled(id).await.unwrap();
    let queued = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert_eq!(queued.receipt, command.receipt);
    assert!(queued.work.dispatch.is_none() && queued.work.lease.is_none());
    assert!(probe.inputs().is_empty());
    assert_eq!(harness.stored(&agent.id).await, agent);
    harness.registry.detach_owner(&owner.token);
    owner
        .run(install_retained_receiver(&harness, &agent))
        .await
        .unwrap();
    let ready = harness.stored(&agent.id).await;
    assert!(ready.work.is_settled());
    assert_eq!(Harness::target(&ready), target);
    assert!(harness.registry.target_is_attached(&target));

    worker.run_scheduled(id).await.unwrap();
    let response = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.headers()["x-cma-command-id"], id.as_str());
    drop(response);
    let dispatched = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(dispatched.receipt, command.receipt);
    assert!(dispatched.work.dispatch.is_some());
    assert_eq!(probe.inputs().len(), 1);

    probe.release_reply();
    worker.run_scheduled(id).await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(probe.inputs().len(), 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn segmented_claimed_response_recovers_missing_receiver_after_owner_handoff_once() {
    use super::super::first_message_contention_tests::scoped_startup::Fixture;
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::with_segment_adoption(client.clone(), true).await;
    let admitted = fixture.admit("segmented-receiver-handoff", None).await;
    fixture.run_startup(&admitted.id).await;
    let ready = fixture.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let first_owner = fixture.authority(&ready).await;
    let old = fixture.coordinator;
    let harness = fixture.harness;
    let database = fixture.database;
    crate::store::skill_result_test_support::enable_segments(&harness.store, &ready).await;
    first_owner
        .run(harness.store.append_agent_log_keyed(
            &ready.id,
            &AgentLogPublicationIdentity {
                key: "receiver-handoff-adoption".into(),
                fingerprint: [7; 32],
                appended_at: layer2_core::now_rfc3339(),
            },
            AgentLogKind::AvailableCommandsSet { commands: vec![] },
        ))
        .await
        .unwrap()
        .unwrap();
    crate::store::skill_result_test_support::assert_format(&harness.store, &ready.id, true).await;
    let agent = harness.stored(&ready.id).await;
    let successor_store = Arc::new(
        MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap()
            .with_segment_adoption_enabled(true)
            .enable_agent_ownership("next-manager".into())
            .await
            .unwrap()
            .with_prepared_active_proof_for_test(&agent.id)
            .await,
    );
    let next = OwnershipCoordinator::register(
        successor_store.agent_ownership.as_ref().unwrap().clone(),
        member("next-manager"),
    )
    .await
    .unwrap();
    exercise(
        harness,
        agent.clone(),
        &old,
        &first_owner,
        next,
        successor_store.clone(),
        Some(&database),
    )
    .await;
    crate::store::skill_result_test_support::assert_format(&successor_store, &agent.id, true).await;
    database.drop().await.unwrap();
}

async fn assert_current_proof(database: Option<&mongodb::Database>, agent: &Agent) {
    use mongodb::bson::{doc, Document};
    let Some(database) = database else {
        return;
    };
    let query = doc! {"_id":agent.id.as_str()};
    let aggregate = database
        .collection::<Document>("agents")
        .find_one(query.clone())
        .await
        .unwrap()
        .unwrap();
    let proof = database
        .collection::<Document>("agent_log_active_proofs_v1")
        .find_one(query)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        proof.get_i64("agent_revision").unwrap() as u64,
        agent.revision
    );
    assert_eq!(
        proof
            .get_document("head")
            .unwrap()
            .get_i64("revision")
            .unwrap(),
        aggregate.get_i64("agent_log_head_revision").unwrap()
    );
}

async fn install_retained_receiver<S: FixtureStore>(harness: &Harness<S>, agent: &Agent) {
    let sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let open = agent
        .work
        .original_open
        .as_ref()
        .expect("original Open receipt");
    let binding = sandbox.runtime.as_ref().unwrap();
    let conversation_id = agent.conversation.conversation_id.as_ref().unwrap();
    let generation = agent.conversation.runtime_generation.unwrap();
    let fence = agent.operation_fence();
    assert!(fence > 0);
    assert_eq!(harness.runtime.as_str(), binding.runtime_id);
    let options = crate::sandbox::runtime_options(agent, &sandbox, &worktree);
    let identity = HostedAttachmentIdentity {
        runtime: harness.runtime.clone(),
        slot: options.slot.clone(),
        authority_fence: fence,
        boot_id: binding.boot_id.clone().unwrap(),
        rt_op_id: open.operation_id.clone(),
        conversation_id: ConversationId::new(conversation_id.as_str()),
        stream_id: None,
    };
    let request = AgentOpenRequest::new(&open.operation_id, options, Some(conversation_id.clone()));
    let (updates, receive) = mpsc::channel(256);
    let channel = with_hosted_attachment_identity(
        identity,
        harness.adapter.reconnect_agent(
            &harness.runtime,
            fence,
            &request,
            (&request.options).into(),
            conversation_id,
            updates,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        channel.conversation_id.as_deref(),
        Some(conversation_id.as_str())
    );
    assert_eq!(&harness.stored(&agent.id).await, agent);
    let attachment = harness
        .registry
        .attach(
            agent.id.clone(),
            conversation_id.clone(),
            generation,
            fence,
            agent.capabilities.clone(),
            channel.input,
            receive,
            harness.updates.clone(),
        )
        .unwrap();
    harness.registry.publish_and_activate(&attachment).unwrap();
}

async fn admitted<S: FixtureStore>(harness: &Harness<S>) -> AdmittedAgentCommand {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let page = harness
                .store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap();
            if let Some(command) = page.items.into_iter().next() {
                return command;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("public command admitted")
}

async fn exercise<S: FixtureStore>(
    mut harness: Harness<S>,
    agent: Agent,
    old: &OwnershipCoordinator,
    first_owner: &Arc<layer2_core::agent_ownership::Authority>,
    next: Arc<OwnershipCoordinator>,
    successor_store: Arc<S>,
    database: Option<&mongodb::Database>,
) {
    let target = AgentRuntimeTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    };
    let old_guard = first_owner
        .run(async {
            layer2_core::sandbox::agent_io::reconnect_guard_for_test(
                harness.registry.clone(),
                target.clone(),
            )
        })
        .await
        .unwrap();
    old.begin_drain().await;
    old.handoff(first_owner, async {
        harness.registry.detach_owner(&first_owner.token);
        Ok(())
    })
    .await
    .unwrap();

    harness.store = successor_store;
    harness.updates = DurableAgentUpdateRecorder::new(harness.store.clone());
    harness.registry = Arc::new(LiveAgentRegistry::default());
    harness.registry.install_ownership(next.clone());
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        AgentWorkerConfig::new("next-agent-worker", DEPLOYMENT_ID)
            .with_ownership(Some(next.clone())),
    );
    // A missing receiver without current ownership cannot change durable work.
    AgentRuntimeRegistry::recover_missing_attachment(harness.registry.as_ref(), &target).await;
    assert_eq!(harness.stored(&agent.id).await, agent);
    assert!(first_owner
        .run(AgentRuntimeRegistry::recover_missing_attachment(
            harness.registry.as_ref(),
            &target
        ))
        .await
        .is_err());
    assert_eq!(harness.stored(&agent.id).await, agent);

    let probe = runtime_tests::RuntimeProbe::gated();
    let (router, worker) =
        conversation_router_with_probe(&harness, Some(probe.clone()), "handoff-command-worker")
            .await;
    let worker = worker.with_ownership(Some(next.clone()));
    let router = authenticated(router, &harness);
    let pending = tokio::spawn({
        let router = router.clone();
        let request = Route::ResponsesV2.request(&agent.id, "continue after owner handoff");
        async move { router.oneshot(request).await.unwrap() }
    });
    let command = admitted(&harness).await;
    let id = &command.receipt.envelope.command_id;
    worker.run_scheduled(id).await.unwrap();
    let queued = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert_eq!(queued.receipt, command.receipt);
    assert_eq!(queued.queue_deadline, command.queue_deadline);
    assert!(queued.work.dispatch.is_none() && queued.work.lease.is_none());
    assert!(probe.inputs().is_empty());
    assert_eq!(harness.stored(&agent.id).await, agent);
    assert_current_proof(database, &agent).await;
    assert!(!harness
        .store
        .due_agent_work(&layer2_core::now_rfc3339(), 32)
        .await
        .unwrap()
        .contains(&agent.id));
    let current_owner = next.acquire(&agent.id).await.unwrap().unwrap();
    assert!(
        AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &target)
            .await
            .is_err()
    );
    let (observed, observed_rx) = oneshot::channel();
    let (resume, resume_rx) = oneshot::channel();
    *harness.registry.before_missing_attachment.lock().unwrap() = Some((observed, resume_rx));
    let delayed = tokio::spawn({
        let registry = harness.registry.clone();
        let target = target.clone();
        let owner = current_owner.clone();
        async move {
            owner
                .run(AgentRuntimeRegistry::recover_missing_attachment(
                    registry.as_ref(),
                    &target,
                ))
                .await
                .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(5), observed_rx)
        .await
        .unwrap()
        .unwrap();
    current_owner
        .run(install_retained_receiver(&harness, &agent))
        .await
        .unwrap();
    let target_key = LiveAgentTarget {
        agent_id: target.agent_id.clone(),
        conversation_id: target.conversation_id.clone(),
        runtime_generation: target.runtime_generation,
    };
    let published = harness
        .registry
        .published_attachment(&target_key)
        .unwrap()
        .identity();
    assert_eq!(published.authority_fence, agent.operation_fence());
    assert_current_proof(database, &agent).await;
    resume.send(()).unwrap();
    delayed.await.unwrap();
    assert_eq!(
        harness
            .registry
            .published_attachment(&target_key)
            .unwrap()
            .identity(),
        published,
        "a concurrent publication wins after the initial missing-receiver observation"
    );
    assert_eq!(harness.stored(&agent.id).await, agent);
    worker.run_scheduled(id).await.unwrap();
    let response = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-cma-command-id"], id.as_str());
    drop(response);
    let dispatched = harness.store.get_command(id).await.unwrap().unwrap();
    assert!(dispatched.work.dispatch.is_some());
    assert_eq!(dispatched.receipt, command.receipt);
    assert_eq!(dispatched.queue_deadline, command.queue_deadline);
    assert_eq!(probe.inputs().len(), 1);
    assert_eq!(probe.inputs()[0].0, target);
    probe.release_reply();

    let response_id = command.receipt.response_id.as_ref().unwrap();
    let path = format!("/api/v2/responses/{response_id}");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response: Value = serde_json::from_str(&read(&router, &path).await).unwrap();
            if response["status"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    worker.run_scheduled(id).await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    let done = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(done.status, AgentResponseStatus::Completed);
    assert_eq!(done.receipt, command.receipt);
    assert_eq!(done.work.dispatch, dispatched.work.dispatch);
    assert_eq!(probe.inputs().len(), 1);
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    let logs = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(logs.len() as u64, ready.conversation.last_seq);
    assert!(logs
        .iter()
        .enumerate()
        .all(|(index, entry)| entry.seq == index as u64 + 1));
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::TurnStarted { .. }))
            .count(),
        1
    );
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::TurnCompleted { .. }))
            .count(),
        1
    );

    // An unscoped call and a stale guard have no authority over the replacement.
    assert_eq!(
        AgentRuntimeRegistry::request_reconnect(harness.registry.as_ref(), &target).await,
        Err(AgentRuntimeError::StaleGeneration)
    );
    drop(old_guard);
    tokio::task::yield_now().await;
    assert_eq!(harness.stored(&agent.id).await, ready);
    assert!(
        AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &target)
            .await
            .is_ok()
    );

    // This is the guard used by cancelled settings and managed context writes.
    // Dropping it outside the scope must re-enter its captured authority.
    let guard = current_owner
        .run(async {
            layer2_core::sandbox::agent_io::reconnect_guard_for_test(
                harness.registry.clone(),
                target.clone(),
            )
        })
        .await
        .unwrap();
    drop(guard);
    tokio::time::timeout(Duration::from_secs(5), async {
        while AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &target)
            .await
            .is_ok()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(harness.stored(&agent.id).await, ready);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn waiting_message_retries_when_retained_connection_hold_ends() {
    use super::super::connection_contention_tests::with_heartbeat;
    use super::super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::agent_scheduler::AgentScheduler;
    use crate::sandbox::live_agents::OnDemandAttachments;
    use futures_util::FutureExt as _;
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use mongodb::bson::{doc, Document};
    use tokio::sync::{watch, Notify};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let wake = Arc::new(Notify::new());
    let demand = Arc::new(OnDemandAttachments::new(wake.clone()));
    let (command_wake, _) = tokio::sync::broadcast::channel(8);
    let fixture = Fixture::with_config(
        client,
        false,
        false,
        Arc::new(EmptyAgentSkillResolver),
        |config| {
            let mut config = config
                .with_lazy_idle_attachments(demand.clone())
                .with_command_wake(command_wake.clone());
            config.retry_delay = Duration::from_secs(5);
            config
        },
    )
    .await;
    let agent = fixture.admit("retained-retry-waiting-message", None).await;
    fixture.run_startup(&agent.id).await;
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let owner = fixture.authority(&ready).await;

    let harness = &fixture.harness;
    let (services, context) = projection_components(harness, None).await;
    let (router, _) = v2_tests::compose(
        harness,
        services,
        context.clone(),
        "retained-retry-command-worker",
    );
    // Admission uses the SDK router, and execution must reach the live input
    // sender because the fixture counts acceptances at the backing Runtime.
    let worker = v2_tests::command_worker_for_live_registry(
        harness,
        context,
        "retained-retry-command-worker",
    )
    .with_ownership(Some(fixture.coordinator.clone()));
    let router = authenticated(router, harness);
    let request = Route::ResponsesV2.request(&ready.id, "Retry this message when the hold ends");
    let reply = tokio::spawn({
        let owner = owner.clone();
        async move { owner.run(router.oneshot(request)).await.unwrap().unwrap() }
    });
    let original = admitted(harness).await;
    let id = &original.receipt.envelope.command_id;
    assert_eq!(original.status, AgentResponseStatus::Queued);
    assert!(original.work.dispatch.is_none());

    // Use the real queued ledger row with a hold observed just before the
    // boundary and demand read after it. Even a live demand TTL must re-wake.
    demand.request(&ready.id);
    assert!(wake.notified().now_or_never().is_some());
    let crossed_until = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let observed_at = SystemTime::UNIX_EPOCH + Duration::from_secs(crossed_until - 1);
    demand
        .schedule_retained_retry(&harness.store, &ready.id, observed_at, crossed_until)
        .await;
    assert!(
        wake.notified().now_or_never().is_some(),
        "crossed hold wakes immediately"
    );
    assert!(wake.notified().now_or_never().is_none(), "one notification");
    assert!(demand.is_requested(&ready.id));
    demand.clear(&ready.id);
    demand
        .assert_elapsed_retry_wake_is_replaced(&harness.store, &ready.id)
        .await;

    fixture.detach(&owner);
    harness.backend.fail_next(
        layer3_adapter::wire::WireOperation::RuntimeStatus,
        "fixture_connection_refused",
        "The retained receiver refused one connection",
    );
    let (shutdown, signal) = watch::channel(false);
    let scheduler = AgentScheduler::new(
        harness.worker.clone(),
        harness.store.agent_admitted.clone(),
        DispatchRouting::fixture(),
    )
    .with_ownership_acquired_wake(wake)
    .with_event_driven_reconciliation(Arc::new(Notify::new()), true)
    .spawn(signal.clone());
    let commands = crate::commands::CommandScheduler::new(worker.clone())
        .with_turn_terminal_wake(command_wake)
        .spawn(signal);
    let agents = fixture.database.collection::<Document>("agents");
    let ready_at = with_heartbeat(&fixture.coordinator, async {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let row = agents
                    .find_one(doc! {"_id": ready.id.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                if let Ok(marker) = row.get_document("retained_connection_retry_v1") {
                    assert_eq!(
                        marker.get_str("class").unwrap(),
                        "agent_runtime_unavailable"
                    );
                    let at = marker.get_str("ready_at").unwrap();
                    assert_eq!(marker.get_str("until").unwrap(), at);
                    break SystemTime::UNIX_EPOCH
                        + Duration::from_secs(layer2_core::seconds_from_rfc3339(at).unwrap());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("production reconciliation recorded the first refusal")
    })
    .await;
    let waiting = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(waiting.status, AgentResponseStatus::Queued);
    assert_eq!(waiting.receipt, original.receipt);
    assert!(waiting.work.dispatch.is_none());
    assert!(harness.backend.prompt_acceptances().is_empty());
    println!("RETAINED_CONNECTION_RETRY command={id} ready_at={ready_at:?}");

    let started = with_heartbeat(&fixture.coordinator, async {
        let remaining = (ready_at + Duration::from_secs(2))
            .duration_since(SystemTime::now())
            .unwrap();
        tokio::time::timeout(remaining, async {
            loop {
                if !harness.backend.prompt_acceptances().is_empty() {
                    break SystemTime::now();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
    })
    .await;
    if started.is_err() {
        let command = harness.store.get_command(id).await.unwrap().unwrap();
        eprintln!(
            "RETAINED_CONNECTION_RETRY timeout_at={:?} status={:?} lease={:?} dispatch={:?} failure={:?} deferred={:?}",
            SystemTime::now(),
            command.status,
            command.work.lease,
            command.work.dispatch,
            command.work.failure,
            command.work.deferred_attempts,
        );
    }
    let started = started.expect("the queued message started within two seconds of its hold end");
    println!(
        "RETAINED_CONNECTION_RETRY start_after_ready_ms={}",
        started
            .duration_since(ready_at)
            .expect("never start before the hold ends")
            .as_millis()
    );
    let response = tokio::time::timeout(Duration::from_secs(5), reply)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.headers()["x-cma-command-id"], id.as_str());
    drop(response);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    commands.await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(harness.backend.prompt_acceptances().len(), 1);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn closed_input_keeps_active_output_and_reconnects_for_the_waiting_message() {
    use super::super::connection_contention_tests::with_heartbeat;
    use super::super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::live_agents::OnDemandAttachments;
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use layer3_adapter::{PromptIdentity, PromptResponse, TurnStopReason};
    use tokio::sync::Notify;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let wake = Arc::new(Notify::new());
    let demand = Arc::new(OnDemandAttachments::new(wake.clone()));
    let fixture = Fixture::with_config(
        mongodb::Client::with_uri_str(&uri).await.unwrap(),
        false,
        false,
        Arc::new(EmptyAgentSkillResolver),
        |config| config.with_lazy_idle_attachments(demand.clone()),
    )
    .await;
    let initial = fixture.admit("closed-input-live-output", None).await;
    fixture.run_startup(&initial.id).await;
    let agent = fixture.stored(&initial.id).await;
    let target = Harness::target(&agent);
    let owner = fixture.authority(&agent).await;
    let harness = &fixture.harness;
    let published = harness.registry.published_attachment(&target).unwrap();
    let fence = published.identity().authority_fence;
    let (output, receive) = mpsc::channel(4);
    let writer = ConversationInputSender::spawn(4, |input| async move {
        match input {
            ConversationInput::Cancel => {
                Err(AdapterError::Unavailable("fixture input closed".into()))
            }
            _ => Ok(()),
        }
    });
    fixture.detach(&owner);
    let original = owner
        .run(async {
            let staged = harness
                .registry
                .attach(
                    target.agent_id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    fence,
                    agent.capabilities.clone(),
                    writer.clone(),
                    receive,
                    harness.updates.clone(),
                )
                .unwrap();
            harness.registry.publish_and_activate(&staged).unwrap();
            staged
        })
        .await
        .unwrap();

    with_heartbeat(&fixture.coordinator, async {
        let caller = layer2_core::Caller::new(
            agent.owner.clone(),
            layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
        );
        let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
        owner
            .run(operations.send_message(&caller, &agent.id, "Original turn".into()))
            .await.unwrap().unwrap();
        let working = fixture.stored(&agent.id).await;
        assert_eq!(working.status, AgentStatus::Working);
        let turn = working.conversation.active_turn.unwrap();

        assert!(writer.send(ConversationInput::Cancel).await.is_err());
        tokio::time::timeout(Duration::from_secs(1), async {
            while !writer.is_closed() {
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert_eq!(fixture.reconcile_connections().await, 0);
        assert!(harness.registry.owned_target_is_recording(&target, &owner.token));
        assert!(!output.is_closed());
        assert_eq!(fixture.stored(&agent.id).await.conversation.active_turn, Some(turn));

        let (services, context) = projection_components(harness, None).await;
        let (router, _) = v2_tests::compose(harness, services, context.clone(), "closed-input-router");
        let worker = v2_tests::command_worker_for_live_registry(harness, context, "closed-input-worker")
            .with_ownership(Some(fixture.coordinator.clone()));
        let router = authenticated(router, harness);
        let request = Route::ResponsesV2.request(&agent.id, "Follow the original turn");
        let reply = tokio::spawn({
            let owner = owner.clone();
            async move { owner.run(router.oneshot(request)).await.unwrap().unwrap() }
        });
        let queued = admitted(harness).await;
        let id = &queued.receipt.envelope.command_id;
        assert_eq!(queued.status, AgentResponseStatus::Queued);
        assert!(queued.work.dispatch.is_none());

        output.send(ConversationUpdate::Said(layer3_adapter::SessionUpdate::AgentMessageChunk(
            layer3_adapter::ContentChunk::new("output after input closed".into()),
        ))).await.unwrap();
        output.send(ConversationUpdate::TurnEndedForPrompt {
            prompt_id: PromptIdentity::new(&target.conversation_id, target.runtime_generation, turn),
            response: PromptResponse::new(TurnStopReason::EndTurn),
        }).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.stored(&agent.id).await.conversation.active_turn.is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("original recorder committed the terminal output");
        let logs = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(logs.iter().filter(|entry| matches!(
            &entry.kind, AgentLogKind::AgentMessage { content } if content == "output after input closed"
        )).count(), 1);

        worker.run_scheduled(id).await.unwrap();
        assert!(demand.is_requested(&agent.id));
        let waiting = harness.store.get_command(id).await.unwrap().unwrap();
        assert_eq!(waiting.receipt, queued.receipt);
        assert!(waiting.work.dispatch.is_none());
        assert_eq!(fixture.reconcile_connections().await, 1, "closed input needs a new link");
        let replacement = harness.registry.published_attachment(&target).unwrap();
        assert_ne!(replacement.identity(), original.identity());
        assert_eq!(replacement.identity().authority_fence, fence);
        harness.registry.connection_ended(original.identity()).await;
        assert_eq!(harness.registry.published_attachment(&target), Some(replacement.clone()));
        assert_eq!(fixture.reconcile_connections().await, 0, "healthy input is reused");
        assert_eq!(harness.registry.published_attachment(&target), Some(replacement));

        for _ in 0..2 {
            let rebound = AgentRuntimeRegistry::resolve(harness.registry.as_ref(), &target).await.unwrap();
            // The Runtime fixture closes its writer on a legacy prompt before any
            // prompt reaches the Runtime. Its output side stays connected.
            assert!(rebound.input.send(ConversationInput::Prompt(vec!["fixture writer loss".into()])).await.is_err());
            tokio::time::timeout(Duration::from_secs(1), async {
                while !rebound.input.is_closed() {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();
            demand.request(&agent.id);
            wake.notified().await;
            let pacing = harness.registry.retained_repeat_delay_ms(&target, &owner.token, fence, None).unwrap();
            let measured = tokio::time::Instant::now();
            assert_eq!(fixture.reconcile_connections().await, 0, "a second open waits for the same witness's hold");
            assert_eq!(harness.registry.published_attachment(&target).unwrap().identity().authority_fence, fence);
            tokio::time::timeout(Duration::from_secs(7), wake.notified()).await.expect("waiting message wakes at the repeat deadline");
            assert!(measured.elapsed() >= Duration::from_millis(pacing.saturating_sub(10)));
            assert_eq!(fixture.reconcile_connections().await, 1);
            assert!(harness.backend.prompt_acceptances().is_empty());
        }

        worker.run_scheduled(id).await.unwrap();
        let response = tokio::time::timeout(Duration::from_secs(5), reply)
            .await.unwrap().unwrap();
        assert_eq!(response.headers()["x-cma-command-id"], id.as_str());
        drop(response);
        worker.run_scheduled(id).await.unwrap();
        let accepted = harness.backend.prompt_acceptances();
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].conversation_id, ConversationId::new(target.conversation_id.as_str()));
    }).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn closed_input_rejoins_the_active_turn_for_its_queued_control() {
    use super::super::connection_contention_tests::with_heartbeat;
    use super::super::first_message_contention_tests::scoped_startup::Fixture;
    use cma_runtime_wire::hosted::acp_inbound::{permission_id, permission_locator};
    use layer2_core::resource_access::ResourceAccessService;
    use layer2_core::sandbox::agent_io::{
        AgentCommand, AgentCommandService, AgentCommandStore, AgentCommandWorkerStore,
        CommandClaimRequest, CommandSubmission, CommandSubmissionSource,
    };
    use layer2_core::sandbox::AgentApprovalDecision;
    use layer3_adapter::{
        PermissionOption, PermissionOptionKind, PermissionRequest, RequestPermissionRequest,
        RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate, ToolCallUpdate,
        ToolCallUpdateFields,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for answer in [false, true] {
        let fixture = Fixture::new(client.clone()).await;
        let agent = fixture.admit("rejoin-active-control", None).await;
        fixture.run_startup(&agent.id).await;
        let agent = fixture.stored(&agent.id).await;
        let owner = fixture.authority(&agent).await;
        let target = Harness::target(&agent);
        let harness = &fixture.harness;
        let witness = harness
            .store
            .read_runtime_attachment(&owner.token, None)
            .await
            .unwrap()
            .unwrap();
        let fence = witness.attachment.authority_fence;
        let stream = witness.attachment.stream_id.unwrap_or_else(|| {
            uuid::Uuid::new_v5(
                &uuid::Uuid::NAMESPACE_OID,
                format!(
                    "{}\0{}\0{}",
                    witness.attachment.boot_id,
                    witness.attachment.rt_op_id,
                    agent.id.as_str()
                )
                .as_bytes(),
            )
        });
        let writer = ConversationInputSender::spawn(1, |input| async {
            match input {
                ConversationInput::Prompt(_) => {
                    Err(AdapterError::Unavailable("fixture input closed".into()))
                }
                _ => Ok(()),
            }
        });
        let (output, receive) = mpsc::channel(4);
        fixture.detach(&owner);
        let original = owner
            .run(async {
                let recording = harness
                    .registry
                    .attach(
                        target.agent_id.clone(),
                        target.conversation_id.clone(),
                        target.runtime_generation,
                        fence,
                        agent.capabilities.clone(),
                        writer.clone(),
                        receive,
                        harness.updates.clone(),
                    )
                    .unwrap();
                harness.registry.publish_and_activate(&recording).unwrap();
                recording
            })
            .await
            .unwrap();

        with_heartbeat(&fixture.coordinator, async {
            let caller = layer2_core::Caller::new(agent.owner.clone(), layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]));
            let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
            owner.run(operations.send_message(&caller, &agent.id, "Original active turn".into())).await.unwrap().unwrap();
            assert!(writer.send(ConversationInput::Prompt(vec!["fixture writer loss".into()])).await.is_err());
            tokio::time::timeout(Duration::from_secs(1), async {
                while !writer.is_closed() { tokio::task::yield_now().await; }
            }).await.unwrap();
            let options = vec![PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce)];
            let locator = permission_locator(&target.conversation_id, &serde_json::json!(19), &options);
            let approval_id = permission_id(&locator);
            if answer {
                let (ack, mut acks) = mpsc::channel(1);
                let update = RuntimeOutputUpdate::new(ConversationUpdate::Asked(PermissionRequest {
                id: approval_id.clone(),
                locator: Some(locator),
                request: RequestPermissionRequest::new(target.conversation_id.clone(),
                    ToolCallUpdate::new("fixture-read", ToolCallUpdateFields::new().title("Read fixture")), options),
                }), true);
                output.send(ConversationUpdate::RuntimeOutput {
                receipt: RuntimeOutputReceipt::new(RuntimeOutputSource {
                    stream_id: stream.to_string(), cursor: 1, native_conversation_id: target.conversation_id.clone(), payload_sha256: "a".repeat(64),
                }, ack),
                    update: Some(update),
                }).await.unwrap();
                assert_eq!(tokio::time::timeout(Duration::from_secs(5), acks.recv()).await.unwrap().unwrap().cursor, 1);
            }
            let before = fixture.stored(&agent.id).await;
            let turn = before.conversation.active_turn.unwrap();
            assert_eq!(before.status, if answer { AgentStatus::WaitingApproval } else { AgentStatus::Working });
            assert_eq!(fixture.reconcile_connections().await, 0);

            let access = Arc::new(v2_tests::Authority(agent.owner.clone()));
            let service = AgentCommandService::new(harness.store.clone(), Arc::new(ResourceAccessService::new(harness.store.clone(), access.clone())), access);
            let command = if answer {
                AgentCommand::AnswerApproval { approval_id: approval_id.clone(), decision: AgentApprovalDecision::Allow }
            } else { AgentCommand::Interrupt };
            let receipt = service.admit(&v2_tests::context(&agent.owner), "local-sdk-conformance", CommandSubmissionSource::Api, CommandSubmission {
                agent_id: agent.id.clone(), command, idempotency_key: "control-on-closed-input".into(), expected_agent_revision: None, requested_model: None,
            }).await.unwrap().receipt;
            let id = &receipt.command_id;
            let after_admission = fixture.stored(&agent.id).await;
            let exact = harness.store.read_retained_control_handoff(&owner.token, &after_admission).await.unwrap().unwrap();
            assert_eq!(exact.turn, turn);
            use layer3_adapter::hosted::RetainedControlOutput;
            match (answer, exact.output) {
                (true, RetainedControlOutput::Committed(receipt)) => assert_eq!(receipt.cursor, 1),
                (false, RetainedControlOutput::Uncommitted { .. }) => {}
                _ => panic!("unexpected retained output position for the control"),
            }
            assert!(harness.registry.owned_target_is_recording(&target, &owner.token));
            assert!(!output.is_closed());
            let (opening, captured) = tokio::sync::oneshot::channel();
            let (resume, continue_open) = tokio::sync::oneshot::channel();
            *harness.registry.before_control_handoff.lock().unwrap() = Some((opening, continue_open));
            let do_race = async {
                tokio::time::timeout(Duration::from_secs(5), captured).await.unwrap().unwrap();
                let queued = harness.store.get_command(id).await.unwrap().unwrap();
                let now = SystemTime::now();
                let claimed = harness.store.claim_observed_command(
                    CommandClaimRequest {
                        agent_id: agent.id.clone(),
                        holder: "control-during-reconnect".into(),
                        now: layer2_core::rfc3339_at(now),
                        expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(10)),
                    },
                    id,
                    queued.revision,
                ).await.unwrap().unwrap();
                let claim = claimed.work.lease.unwrap().claim;
                harness.store.release_command_claim(&claim, layer2_core::now_rfc3339()).await.unwrap();
                let released = harness.store.get_command(id).await.unwrap().unwrap();
                assert!(released.revision > queued.revision);
                assert_eq!(released.status, AgentResponseStatus::Queued);
                assert!(released.work.dispatch.is_none());

                let (ack, mut acks) = mpsc::channel(1);
                let cursor = if answer { 2 } else { 1 };
                output.send(ConversationUpdate::RuntimeOutput {
                    receipt: RuntimeOutputReceipt::new(RuntimeOutputSource {
                        stream_id: stream.to_string(), cursor,
                        native_conversation_id: target.conversation_id.clone(),
                        payload_sha256: "b".repeat(64),
                    }, ack),
                    update: None,
                }).await.unwrap();
                assert_eq!(tokio::time::timeout(Duration::from_secs(5), acks.recv()).await.unwrap().unwrap().cursor, cursor);
                let progress = fixture.stored(&agent.id).await;
                assert!(crate::sandbox::agent_worker::same_control_activation_agent(&after_admission, &progress));
                let mut different = progress.clone();
                different.work.next_fence += 1;
                assert!(!crate::sandbox::agent_worker::same_control_activation_agent(&after_admission, &different));
                resume.send(()).unwrap();
            };
            let (attached, ()) = tokio::join!(fixture.reconcile_connections(), do_race);
            assert_eq!(attached, 1);
            let replacement = harness.registry.published_attachment(&target).unwrap();
            assert_ne!(replacement.identity(), original.identity());
            harness.registry.connection_ended(original.identity()).await;
            assert_eq!(harness.registry.published_attachment(&target), Some(replacement));

            let (_, context) = projection_components(harness, None).await;
            let worker = v2_tests::command_worker_for_live_registry(harness, context, "rejoin-control-worker")
                .with_ownership(Some(fixture.coordinator.clone()));
            worker.run_scheduled(id).await.unwrap();
            worker.run_scheduled(id).await.unwrap();
            let delivered = harness.store.get_command(id).await.unwrap().unwrap();
            assert_eq!(delivered.work.dispatch.unwrap().turn_sequence, turn);
            assert_eq!(fixture.stored(&agent.id).await.conversation.active_turn, Some(turn));
            let logs = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
            assert_eq!(logs.iter().filter(|entry| matches!(&entry.kind, AgentLogKind::ApprovalResolved { approval_id: id, .. } if id == &approval_id)).count(), usize::from(answer));
            assert!(harness.backend.prompt_acceptances().is_empty());
            assert_eq!(harness.backend.control_acceptances(), (usize::from(!answer), usize::from(answer)));
        }).await;
        fixture.database.drop().await.unwrap();
    }
}
