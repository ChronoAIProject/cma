use super::super::work_tests::{claim_request, live_request, message_mutation};
use super::*;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};

pub(super) fn pair(control: TargetedControlReservation) -> InterruptingMessageReservation {
    let mut message = control.command.clone();
    message.envelope.command_id = AgentCommandId::generate();
    message.response_id = Some(AgentResponseId::generate());
    message.envelope.command = AgentCommand::Message {
        input: AgentInput::text("Replacement input"),
        order: AgentInputOrder::InterruptAfterTurn {
            turn_sequence: control.target.turn_sequence,
        },
        metadata: Default::default(),
    };
    message.envelope.request_fingerprint = message.envelope.command.fingerprint().unwrap();
    let audit = message.admission_audit.as_mut().unwrap();
    audit.capability = layer2_core::resource_access::ResourceCapability::Interact;
    audit.observations[0].capabilities = vec![audit.capability];
    let request = InterruptingMessageReservation { control, message };
    request.validate().unwrap();
    request
}

pub(super) async fn finish(
    store: &MongoSandboxStore,
    agent: &Agent,
    source: &AdmittedAgentCommand,
) -> Agent {
    DurableAgentUpdateRecorder::new(std::sync::Arc::new(store.clone()))
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &layer3_adapter::ConversationUpdate::TurnEnded(layer3_adapter::PromptResponse::new(
                layer3_adapter::TurnStopReason::Cancelled,
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    store
        .reconcile_command(&source.receipt.envelope.command_id)
        .await
        .unwrap();
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn stop_and_replacement_read_control_and_source_with_the_resource_snapshot() {
    let mut counts = Vec::new();
    for paired in [false, true] {
        let (client, name) = database("control_source_reads").await;
        let (_, _, request, _) = composed(&name, &client).await;
        let reads = Arc::new(AtomicU64::new(0));
        let counter = reads.clone();
        let patches = Arc::new(AtomicU64::new(0));
        let patch_count = patches.clone();
        let standalone = Arc::new(AtomicU64::new(0));
        let fence_count = standalone.clone();
        let batches = Arc::new(Mutex::new(Vec::new()));
        let captured = batches.clone();
        let first = Arc::new(Mutex::new(Vec::new()));
        let first_commands = first.clone();
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command.get_bool("startTransaction").unwrap_or(false) {
                    first_commands.lock().unwrap().push(
                        event
                            .command
                            .get_str(&event.command_name)
                            .unwrap_or_default()
                            .to_owned(),
                    );
                }
                if let Ok(ops) = event.command.get_array("ops") {
                    let orders = ops
                        .iter()
                        .filter_map(|op| op.as_document()?.get_document("document").ok())
                        .filter_map(|doc| doc.get_i64("agent_order").ok())
                        .collect::<Vec<_>>();
                    if !orders.is_empty() {
                        captured.lock().unwrap().push(orders);
                    }
                }
                if matches!(event.command.get_str("update"), Ok("agent_commands"))
                    && event.command.get_array("updates").is_ok_and(|updates| {
                        updates
                            .iter()
                            .filter_map(|row| row.as_document())
                            .any(|row| {
                                row.get_document("u")
                                    .and_then(|change| change.get_document("$inc"))
                                    .is_ok_and(|fields| {
                                        fields.contains_key("explicit_control_admission_fence")
                                    })
                            })
                    })
                {
                    fence_count.fetch_add(1, Ordering::Relaxed);
                }
                if matches!(event.command.get_str("update"), Ok("agent_commands"))
                    && event.command.get_array("updates").is_ok_and(|updates| {
                        updates
                            .iter()
                            .filter_map(|item| item.as_document())
                            .any(|update| {
                                update
                                    .get_document("u")
                                    .and_then(|change| change.get_document("$set"))
                                    .is_ok_and(|fields| {
                                        fields.contains_key("explicit_control")
                                            || fields.contains_key("turn_cancel")
                                    })
                            })
                    })
                {
                    patch_count.fetch_add(1, Ordering::Relaxed);
                }
                if matches!(event.command.get_str("find"), Ok("agent_commands"))
                    && matches!(event.command.get_bool("autocommit"), Ok(false))
                    && event.command.get_document("filter").is_ok_and(|filter| {
                        filter.contains_key("scope") || filter.contains_key("response_id")
                    })
                {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
        let replica = MongoSandboxStore::open(&Client::with_options(options).unwrap(), &name)
            .await
            .unwrap();
        reads.store(0, Ordering::Relaxed);
        first.lock().unwrap().clear();
        if paired {
            replica
                .reserve_interrupting_message(pair(request))
                .await
                .unwrap();
        } else {
            replica.reserve_targeted_control(request).await.unwrap();
        }
        counts.push(reads.load(Ordering::Relaxed));
        let collection = if paired { "agent_commands" } else { "agents" };
        assert_eq!(first.lock().unwrap().as_slice(), [collection]);
        let hello = client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .unwrap();
        client.database(&name).drop().await.unwrap();
        assert_eq!(patches.load(Ordering::Relaxed), 0, "paired={paired}");
        if hello.get_i32("maxWireVersion").unwrap() >= 25 {
            assert_eq!(standalone.load(Ordering::Relaxed), 0, "paired={paired}");
            let expected = if paired { vec![2, 3] } else { vec![2] };
            assert_eq!(*batches.lock().unwrap(), [expected], "paired={paired}");
        }
    }
    // Only the preflight for incomplete legacy pairs needs a separate lookup.
    assert_eq!(counts, [0, 1]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_reads_a_legacy_half_once_before_target_validation() {
    let (client, name) = database("interruption_half_lookup").await;
    let (store, _, control, _) = composed(&name, &client).await;
    let mut request = pair(control);
    store
        .reserve_command(request.message.clone())
        .await
        .unwrap();
    request.control.target.response_id = AgentResponseId::generate();
    let before = snapshot(&store).await;

    let reads = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&reads);
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(
                event.command_name.as_str(),
                "find" | "aggregate" | "getMore"
            ) && event.command.contains_key("txnNumber")
            {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        }
    }));
    let replica = MongoSandboxStore::open(&Client::with_options(options).unwrap(), &name)
        .await
        .unwrap();
    reads.store(0, Ordering::Relaxed);
    assert_eq!(
        replica
            .reserve_interrupting_message(request)
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        reads.load(Ordering::Relaxed),
        1,
        "classify both command scopes before reading the target"
    );
    assert_eq!(snapshot(&store).await, before);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_replays_across_replicas_after_original_turn_ends() {
    let (client, name) = database("interruption_pair_replay").await;
    let (store, agent, control, source) = composed(&name, &client).await;
    let mut request = pair(control);
    let replica = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut retry = request.clone();
    retry.control.command.envelope.command_id = AgentCommandId::generate();
    retry.message.envelope.command_id = AgentCommandId::generate();
    retry.message.response_id = Some(AgentResponseId::generate());
    let (one, two) = tokio::join!(
        store.reserve_interrupting_message(request.clone()),
        replica.reserve_interrupting_message(retry)
    );
    let accepted = one.unwrap();
    assert_eq!(two.unwrap(), accepted);
    assert_eq!(accepted.control.record.receipt.agent_order, 2);
    assert_eq!(accepted.message.receipt.agent_order, 3);
    assert_ne!(
        accepted.message.receipt.response_id,
        source.receipt.response_id
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        3
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    let next = finish_and_start(&store, &agent, &source).await;
    request.control.observed_agent_revision = next.revision;
    assert_eq!(
        replica
            .reserve_interrupting_message(request.clone())
            .await
            .unwrap(),
        accepted
    );
    for change in 0..3 {
        let mut changed = request.clone();
        match change {
            0 => {
                if let AgentCommand::Message { input, .. } = &mut changed.message.envelope.command {
                    *input = AgentInput::text("Different replacement");
                }
            }
            1 => changed.control.target.response_id = AgentResponseId::generate(),
            _ => {
                changed.control.target.turn_sequence += 1;
                if let AgentCommand::Message { order, .. } = &mut changed.message.envelope.command {
                    *order = AgentInputOrder::InterruptAfterTurn {
                        turn_sequence: changed.control.target.turn_sequence,
                    };
                }
            }
        }
        changed.message.envelope.request_fingerprint =
            changed.message.envelope.command.fingerprint().unwrap();
        let before = snapshot(&store).await;
        assert_eq!(
            replica
                .reserve_interrupting_message(changed)
                .await
                .unwrap_err(),
            CommandLedgerError::IdempotencyConflict
        );
        assert_eq!(snapshot(&store).await, before);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_cannot_adopt_a_legacy_half() {
    for control_exists in [false, true] {
        let (client, name) = database("interruption_partial_pair").await;
        let (store, _, control, _) = composed(&name, &client).await;
        let request = pair(control);
        if control_exists {
            store
                .reserve_targeted_control(request.control.clone())
                .await
                .unwrap();
        } else {
            store
                .reserve_command(request.message.clone())
                .await
                .unwrap();
        }
        let before = snapshot(&store).await;
        assert_eq!(
            store
                .reserve_interrupting_message(request)
                .await
                .unwrap_err(),
            CommandLedgerError::IdempotencyConflict
        );
        assert_eq!(snapshot(&store).await, before);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_rolls_back_control_audits_and_order_when_second_admission_fails() {
    let (client, name) = database("interruption_pair_rollback").await;
    let (store, agent, control, source) = composed(&name, &client).await;
    super::super::budget_tests::configure(&store, &agent.owner).await;
    let request = pair(control);
    let mut full = request.clone();
    full.control.command.queue_capacity = 1;
    full.message.queue_capacity = 1;
    let before = snapshot(&store).await;
    for id in [
        request.control.command.envelope.command_id.clone(),
        source.receipt.envelope.command_id.clone(),
    ] {
        let mut collision = request.clone();
        collision.message.envelope.command_id = id;
        assert_eq!(
            store
                .reserve_interrupting_message(collision)
                .await
                .unwrap_err(),
            CommandLedgerError::Conflict
        );
        assert_eq!(snapshot(&store).await, before);
    }
    assert_eq!(
        store.reserve_interrupting_message(full).await.unwrap_err(),
        CommandLedgerError::QueueFull
    );
    assert_eq!(snapshot(&store).await, before);
    client
        .database(&name)
        .run_command(doc! {
            "collMod": "agent_commands",
            "validator": {"_id": {"$ne": request.message.envelope.command_id.as_str()}},
            "validationLevel": "strict", "validationAction": "error",
        })
        .await
        .unwrap();
    let result = store.reserve_interrupting_message(request.clone()).await;
    client
        .database(&name)
        .run_command(doc! {"collMod": "agent_commands", "validator": {}})
        .await
        .unwrap();
    assert_eq!(result.unwrap_err(), CommandLedgerError::Unavailable);
    assert_eq!(snapshot(&store).await, before);
    assert_eq!(
        store.model_budget.count_documents(doc! {}).await.unwrap(),
        0
    );
    let accepted = store
        .reserve_interrupting_message(request.clone())
        .await
        .unwrap();
    assert_eq!(
        store.reserve_interrupting_message(request).await.unwrap(),
        accepted
    );
    assert_eq!(
        store.model_budget.count_documents(doc! {}).await.unwrap(),
        2
    );
    assert_eq!(accepted.control.record.receipt.agent_order, 2);
    assert_eq!(accepted.message.receipt.agent_order, 3);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn followups_skip_active_turn_across_pages_and_resume_on_handoff_or_completion() {
    use super::super::execution_tests::{cancel_wake_tests::replica, fixture_command_execution};
    use std::time::Duration;
    async fn scan(worker: &AgentCommandWorker) -> Vec<AgentCommandId> {
        let mut cursor = None;
        let mut ids = Vec::new();
        loop {
            let page = worker
                .discover_scheduled(&PageRequest::new(1, cursor).unwrap())
                .await
                .unwrap()
                .page;
            ids.extend(page.items.into_iter().map(|item| item.id));
            cursor = page.next;
            if cursor.is_none() {
                return ids;
            }
        }
    }
    let (client, name) = database("followup_discovery").await;
    let (store, agent, control, source) = composed(&name, &client).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let append = record(
        store
            .reserve_command(live_request(&agent, &parent, "follow"))
            .await
            .unwrap(),
    );
    let pair = store
        .reserve_interrupting_message(pair(control))
        .await
        .unwrap();
    let stop = &pair.control.record.receipt.envelope.command_id;
    let followups = [
        &append.receipt.envelope.command_id,
        &pair.message.receipt.envelope.command_id,
    ];
    let (first, owner) = replica(&store, "owner", 1).await;
    let held = owner.acquire(&agent.id).await.unwrap().unwrap();
    let (second, peer) = replica(&store, "peer", 1).await;
    let (execution, _) = fixture_command_execution(&first, &agent);
    let local = AgentCommandWorker::with_recheck_delay(
        first,
        execution.clone(),
        "owner".into(),
        Duration::from_secs(1),
    )
    .unwrap()
    .with_ownership(Some(owner.clone()));
    // Without head hints only the observed foreign lease suppresses pickup.
    let remote = AgentCommandWorker::new(second, execution, "peer".into())
        .unwrap()
        .with_ownership(Some(peer));
    for _ in 0..2 {
        let current = scan(&local).await;
        assert!(current.contains(stop));
        assert!(followups.iter().all(|id| !current.contains(id)));
        let other = scan(&remote).await;
        assert!(followups.iter().all(|id| !other.contains(id)));
    }
    owner.handoff(&held, async { Ok(()) }).await.unwrap();
    let available = scan(&remote).await;
    assert!(followups.iter().all(|id| available.contains(id)));
    finish(&store, &agent, &source).await;
    let resumed = scan(&local).await;
    assert!(followups.iter().all(|id| resumed.contains(id)));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_after_an_accepted_stop_is_admitted_and_precedes_a_waiting_message() {
    let (client, name) = database("interruption_after_stop").await;
    let (store, agent, control, source) = composed(&name, &client).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut waiting = live_request(&agent, &parent, "waiting");
    waiting.queue_capacity = 8;
    record(store.reserve_command(waiting).await.unwrap());
    let mut stop = control.clone();
    stop.command.envelope.command_id = AgentCommandId::generate();
    stop.command.key_sha256 = command_key_digest("stop-before-message").unwrap();
    let stopped = store.reserve_targeted_control(stop).await.unwrap();
    let accepted = store
        .reserve_interrupting_message(pair(control))
        .await
        .unwrap();
    assert_eq!(stopped.record.receipt.agent_order, 3);
    assert_eq!(accepted.control.record.receipt.agent_order, 4);
    assert_eq!(accepted.message.receipt.agent_order, 5);
    let ready = finish(&store, &agent, &source).await;
    let next = store
        .claim_next_command(claim_request(
            &ready,
            "after-stop",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.receipt, accepted.message.receipt);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_replacement_gets_its_own_turn_before_older_queued_messages() {
    let (client, name) = database("interruption_priority").await;
    let (store, agent, control, source) = composed(&name, &client).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut earlier = Vec::new();
    for key in ["ordinary-one", "ordinary-two"] {
        let mut request = live_request(&agent, &parent, key);
        request.queue_capacity = 8;
        earlier.push(record(store.reserve_command(request).await.unwrap()));
    }
    let request = pair(control);
    let accepted = store
        .reserve_interrupting_message(request.clone())
        .await
        .unwrap();
    assert_eq!(accepted.message.receipt.agent_order, 5);
    assert!(store
        .claim_next_command(claim_request(
            &agent,
            "before-stop",
            &layer2_core::now_rfc3339()
        ))
        .await
        .unwrap()
        .is_none());
    let ready = finish(&store, &agent, &source).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(store
        .claim_observed_command(
            claim_request(
                &ready,
                "stale-ordinary-observation",
                &layer2_core::now_rfc3339()
            ),
            &earlier[0].receipt.envelope.command_id,
            earlier[0].revision,
        )
        .await
        .unwrap()
        .is_none());
    let replacement = store
        .claim_next_command(claim_request(
            &ready,
            "replacement",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replacement.receipt, accepted.message.receipt);
    let claim = &replacement.work.lease.as_ref().unwrap().claim;
    let mut mutation = message_mutation(&ready, &parent, claim);
    mutation
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .intent = layer2_core::sandbox::AgentOperationIntent::send_message("Replacement input");
    mutation.agent_logs[2] = AgentLogKind::OwnerMessage {
        content: "Replacement input".into(),
    };
    store.commit_agent_conversation(mutation).await.unwrap();
    store
        .release_command_claim(claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    let dispatched = store
        .get_command(&replacement.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        dispatched.work.dispatch.as_ref().unwrap().turn_sequence,
        source.work.dispatch.as_ref().unwrap().turn_sequence,
    );
    assert_eq!(
        dispatched.receipt.response_id,
        accepted.message.receipt.response_id
    );
    let active = store.get_agent(&agent.id).await.unwrap().unwrap();
    let ready = finish(&store, &active, &dispatched).await;
    for expected in earlier {
        let claimed = store
            .claim_next_command(claim_request(
                &ready,
                "ordinary",
                &layer2_core::now_rfc3339(),
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.receipt, expected.receipt);
        store
            .reject_command(
                &claimed.work.lease.as_ref().unwrap().claim,
                CommandFailureCode::AuthorityRevoked,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }
    client.database(&name).drop().await.unwrap();
}

#[path = "interrupting_message_race_tests.rs"]
mod races;
