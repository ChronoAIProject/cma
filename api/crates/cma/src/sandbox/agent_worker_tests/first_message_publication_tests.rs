use super::*;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentWorkAuthority, FirstMessageDispatchOutcome};

async fn claimed_dispatch(harness: &mut Harness, prompt: Option<&str>) -> Agent {
    let initial = harness.now;
    let started = tokio::time::Instant::now();
    let admitted = harness
        .admit_with_first_message("dispatch-publication", vec![], prompt)
        .await;
    for _ in 0..5 {
        // Worker publication includes elapsed execution time in ready_at. Carry
        // the same monotonic clock forward before claiming the following step.
        harness.now = initial + started.elapsed();
        assert!(harness
            .worker
            .run_one(&admitted.id, harness.now)
            .await
            .unwrap());
    }
    harness.now = initial + started.elapsed();
    let mut current = harness.stored(&admitted.id).await;
    if current.work.step == AgentWorkStep::None {
        let revision = current.revision;
        current
            .work
            .schedule(AgentWorkStep::DispatchFirstMessage, rfc3339_at(harness.now));
        current.revision += 1;
        harness.store.save_agent(revision, current).await.unwrap();
    }
    harness
        .store
        .claim_agent_work(
            &admitted.id,
            "agent-worker",
            rfc3339_at(harness.now),
            rfc3339_at(harness.now + Duration::from_secs(18 * 60)),
        )
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn dispatch_fixture_advances_across_a_durable_timestamp_boundary() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // Any worker execution time crosses the persisted whole-second boundary.
    // Reusing this original instant for the next claim would make it too early.
    harness.now =
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds) + Duration::from_nanos(999_999_999);
    let original = rfc3339_at(harness.now);
    let claimed = claimed_dispatch(&mut harness, None).await;
    assert!(claimed.work.ready_at > original);
    assert_eq!(claimed.work.step, AgentWorkStep::DispatchFirstMessage);
    assert!(claimed.work.lease.is_some());
}

#[tokio::test]
async fn completed_first_dispatch_retries_revision_contention_without_resending() {
    for prompt in [None, Some("Run once")] {
        let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        harness.now = SystemTime::now();
        let claimed = claimed_dispatch(&mut harness, prompt).await;
        let authority = AgentWorkAuthority::new(
            "agent-worker".into(),
            claimed.work.lease.as_ref().unwrap().fence,
        )
        .unwrap();
        let outcome = AgentOperationService::new(harness.store.clone(), harness.registry.clone())
            .dispatch_queued_first_message(&claimed.id, authority)
            .await
            .unwrap();
        let calls = AtomicUsize::new(0);
        harness
            .worker
            .retry_dispatch_publication(&claimed, &outcome, harness.now, |candidate, at| {
                let attempt = calls.fetch_add(1, Ordering::SeqCst);
                let harness = &harness;
                async move {
                    if attempt < 3 {
                        let mut concurrent = candidate.clone();
                        concurrent.title = Some("Owner title during first turn".into());
                        concurrent.revision += 1;
                        harness
                            .store
                            .save_agent(candidate.revision, concurrent)
                            .await
                            .unwrap();
                    }
                    harness
                        .worker
                        .finish_dispatch_publication(candidate, at)
                        .await
                }
            })
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        let completed = harness.stored(&claimed.id).await;
        assert_eq!(completed.work.step, AgentWorkStep::None);
        assert!(completed.work.lease.is_none());
        assert_eq!(
            completed.title.as_deref(),
            Some("Owner title during first turn")
        );
        assert_eq!(
            harness
                .store
                .agent_log(&claimed.id, 0, 100)
                .await
                .unwrap()
                .iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
                .count(),
            usize::from(prompt.is_some())
        );
        if let Some(record) = completed.conversation.first_message {
            assert_eq!(record.attempt, 1);
            assert_eq!(record.state, FirstMessageDelivery::WriteConfirmed);
        }
    }
}

#[tokio::test]
async fn completed_dispatch_refuses_replaced_authority_and_new_prompt() {
    for changed in ["holder", "fence", "step", "runtime", "stop", "prompt"] {
        let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        harness.now = SystemTime::now();
        let claimed = claimed_dispatch(&mut harness, None).await;
        let calls = AtomicUsize::new(0);
        let result = harness
            .worker
            .retry_dispatch_publication(
                &claimed,
                &FirstMessageDispatchOutcome::NotConfigured,
                harness.now,
                |mut candidate, _| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let store = harness.store.clone();
                    async move {
                        let revision = candidate.revision;
                        candidate.revision += 1;
                        match changed {
                            "holder" => {
                                candidate.work.lease.as_mut().unwrap().holder = "replacement".into()
                            }
                            "fence" => {
                                candidate.work.lease.as_mut().unwrap().fence += 1;
                                candidate.work.next_fence += 1;
                            }
                            "step" => candidate.work.step = AgentWorkStep::PublishConnection,
                            "runtime" => candidate.conversation.runtime_generation = Some(99),
                            "stop" => {
                                candidate.requested_stop_reason = Some(AgentStopReason::Owner)
                            }
                            "prompt" => {
                                candidate.conversation.first_message = Some(
                                    FirstMessageRecord::new(
                                        "late-prompt",
                                        "Do not discard this prompt",
                                        candidate.updated_at.clone(),
                                    )
                                    .unwrap(),
                                )
                            }
                            _ => unreachable!(),
                        }
                        store.save_agent(revision, candidate).await.unwrap();
                        Err(SandboxStoreError::Conflict)
                    }
                },
            )
            .await;
        assert_eq!(result, Err(SandboxStoreError::Conflict), "{changed}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "{changed}");
        assert!(harness.stored(&claimed.id).await.work.lease.is_some());
    }
}

#[tokio::test(start_paused = true)]
async fn completed_dispatch_bounds_contention_and_respects_lease_expiry() {
    for expire in [false, true] {
        let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        harness.now = SystemTime::now();
        let claimed = claimed_dispatch(&mut harness, None).await;
        let calls = AtomicUsize::new(0);
        let result = harness
            .worker
            .retry_dispatch_publication(
                &claimed,
                &FirstMessageDispatchOutcome::NotConfigured,
                harness.now,
                |_, _| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async move {
                        if expire {
                            tokio::time::sleep(Duration::from_secs(18 * 60)).await;
                        }
                        Err(SandboxStoreError::Conflict)
                    }
                },
            )
            .await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        assert_eq!(calls.load(Ordering::SeqCst), if expire { 1 } else { 8 });
        assert_eq!(harness.stored(&claimed.id).await.work, claimed.work);
    }
}

#[tokio::test]
async fn completed_dispatch_cannot_retire_a_different_prompt_attempt() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let claimed = claimed_dispatch(&mut harness, Some("Run once")).await;
    let authority = AgentWorkAuthority::new(
        "agent-worker".into(),
        claimed.work.lease.as_ref().unwrap().fence,
    )
    .unwrap();
    let outcome = AgentOperationService::new(harness.store.clone(), harness.registry.clone())
        .dispatch_queued_first_message(&claimed.id, authority)
        .await
        .unwrap();
    let mut current = harness.stored(&claimed.id).await;
    let revision = current.revision;
    current.conversation.first_message.as_mut().unwrap().attempt += 1;
    current.revision += 1;
    harness
        .store
        .save_agent(revision, current.clone())
        .await
        .unwrap();
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_dispatch_publication(&claimed, &outcome, harness.now, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        })
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(harness.stored(&claimed.id).await, current);
}

#[tokio::test(start_paused = true)]
async fn completed_dispatch_retries_unavailable_and_wakes_command_scheduler() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (wake_tx, mut wake_rx) = tokio::sync::broadcast::channel(8);
    let config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID).with_command_wake(wake_tx);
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
    harness.now = SystemTime::now();
    let claimed = claimed_dispatch(&mut harness, Some("Run once")).await;
    // Verify 150s durable lease cap on DispatchFirstMessage even when 18m was requested.
    let claimed_at = layer2_core::seconds_from_rfc3339(&rfc3339_at(harness.now)).unwrap();
    let lease_expiry =
        layer2_core::seconds_from_rfc3339(&claimed.work.lease.as_ref().unwrap().expires_at)
            .unwrap();
    assert_eq!(lease_expiry.saturating_sub(claimed_at), 150);

    let authority = AgentWorkAuthority::new(
        "agent-worker".into(),
        claimed.work.lease.as_ref().unwrap().fence,
    )
    .unwrap();
    let outcome = AgentOperationService::new(harness.store.clone(), harness.registry.clone())
        .dispatch_queued_first_message(&claimed.id, authority)
        .await
        .unwrap();
    let calls = AtomicUsize::new(0);
    harness
        .worker
        .retry_dispatch_publication(&claimed, &outcome, harness.now, |candidate, at| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            let harness = &harness;
            async move {
                if attempt < 2 {
                    return Err(SandboxStoreError::Unavailable(
                        "transient store blip".into(),
                    ));
                }
                harness
                    .worker
                    .finish_dispatch_publication(candidate, at)
                    .await
            }
        })
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let completed = harness.stored(&claimed.id).await;
    assert_eq!(completed.work.step, AgentWorkStep::None);
    assert!(completed.work.lease.is_none());
    assert_eq!(wake_rx.try_recv().unwrap(), claimed.id);
}

pub(super) async fn ready_commit_reply_loss(recover_attachment: bool) {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use mongodb::bson::{doc, Document};
    use mongodb::{
        event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let app = format!("cma-startup-commit-reply-{}", uuid::Uuid::new_v4().simple());
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let commits = Arc::new(Mutex::new(Vec::new()));
    let trace = commits.clone();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(started) = event {
            if started.command_name == "commitTransaction" {
                trace.lock().unwrap().push((
                    started.command.get_document("lsid").unwrap().clone(),
                    started.command.get_i64("txnNumber").unwrap(),
                ));
            }
        }
    }));
    let mut fixture = Fixture::new(Client::with_options(options).unwrap()).await;
    let agent = fixture
        .harness
        .admit_with_first_message("ready-replay", Vec::new(), Some("Run once"))
        .await;
    let original = fixture.command(&agent).await.unwrap();
    let lease = fixture.admitted_lease(&agent.id).await;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = fixture
        .harness
        .backend
        .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
    let commands = fixture.database.collection::<Document>("agent_commands");
    let armed = tokio::time::timeout(Duration::from_secs(10), async {
        let attempt = fixture.run_startup(&agent.id);
        tokio::pin!(attempt);
        tokio::select! {
            settled = settled => settled.expect("runtime has committed the original Open"),
            finished = &mut attempt => panic!("worker reached {finished:?} before reply release"),
        }
        assert_eq!(
            fixture.harness.stored(&agent.id).await.status,
            AgentStatus::Starting
        );
        assert_eq!(fixture.command(&agent).await.as_ref(), Some(&original));
        assert!(fixture.wake.is_empty());
        assert!(fixture.harness.backend.prompt_acceptances().is_empty());
        commits.lock().unwrap().clear();
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 10_i32},
                "data": {"failCommands": ["commitTransaction"], "appName": &app,
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "injected startup publication acknowledgement loss"}},
            })
            .await
            .unwrap();
        release.send(()).unwrap();
        let outcome = attempt.await;
        (armed, outcome)
    })
    .await;
    let disarmed = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let (armed, outcome) = armed.expect("bounded scoped startup reply recovery");
    assert!(matches!(
        outcome,
        crate::sandbox::agent_worker::ScheduleOutcome::Completed
    ));
    let count = |row: &Document| {
        row.get_i64("count")
            .or_else(|_| row.get_i32("count").map(i64::from))
            .unwrap()
    };
    let commits = std::mem::take(&mut *commits.lock().unwrap());
    let faulted = usize::try_from(count(&disarmed) - count(&armed)).unwrap();
    assert!((2..=commits.len()).contains(&faulted));
    assert!(commits[..faulted]
        .iter()
        .all(|commit| commit == &commits[0]));

    let ready = fixture.harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let retained = fixture.command(&agent).await.unwrap();
    assert_eq!(retained.get("_id"), original.get("_id"));
    assert_eq!(
        retained.get_i64("startup_release_fence").unwrap(),
        lease.op_fence as i64
    );
    assert_eq!(retained.get_str("status").unwrap(), "queued");
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    assert!(matches!(
        fixture.wake.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let snapshot = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(
        commands
            .count_documents(doc! {"agent_id": agent.id.as_str()})
            .await
            .unwrap(),
        1
    );
    let command_id = layer2_core::ids::AgentCommandId(retained.get_str("_id").unwrap().to_owned());
    let authority = fixture
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    if recover_attachment {
        super::first_message_cases::recover_startup_attachment(
            &mut fixture,
            &ready,
            &authority,
            &command_id,
        )
        .await;
    }
    for holder in [
        "original-first-command-worker",
        "replacement-first-command-worker",
    ] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(&fixture.harness, holder)
                .await;
        authority
            .run(worker.run_one(&command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let prompts = fixture.harness.backend.prompt_acceptances();
    let [prompt] = prompts.as_slice() else {
        panic!(
            "expected exactly one native prompt, received {}",
            prompts.len()
        );
    };
    let current = fixture.harness.stored(&agent.id).await;
    let turn = current.conversation.active_turn.unwrap();
    let generation = ready.conversation.runtime_generation.unwrap();
    let command = fixture
        .harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.receipt.envelope.command_id, command_id);
    let dispatch = command.work.dispatch.unwrap();
    assert_eq!(dispatch.turn_sequence, turn);
    assert_eq!(dispatch.runtime_generation, generation);
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = snapshot.agents[&slot].to_string();
    assert_eq!(prompt.slot, slot);
    assert_eq!(prompt.conversation_id.as_str(), conversation);
    assert_eq!(prompt.handle, fixture.harness.runtime);
    assert_eq!(prompt.authority_fence, lease.op_fence);
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(&conversation, generation, turn)
    );
    assert!(matches!(
        prompt.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == "Run once"
    ));
    fixture.database.drop().await.unwrap();
}
