use super::first_message_cases::memory_ready_first_message;
use super::first_message_contention_tests::{scoped_startup::Fixture, StartupControl};
use super::*;
use layer2_core::sandbox::agent_io::{
    AgentCommandStore, AgentCommandWorkerStore, CommandClaimRequest, CommandLedgerError,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use mongodb::bson::{doc, Document};
use mongodb::{options::ClientOptions, Client};

#[tokio::test]
async fn completed_first_dispatch_preserves_concurrent_agent_metadata_without_resending() {
    let (harness, ready, original, fence) = memory_ready_first_message("Run once").await;
    let sends = Arc::new(AtomicUsize::new(0));
    let input = ConversationInputSender::spawn(1, {
        let store = harness.store.clone();
        let sends = sends.clone();
        let id = ready.id.clone();
        move |_| {
            let store = store.clone();
            let sends = sends.clone();
            let id = id.clone();
            async move {
                sends.fetch_add(1, Ordering::SeqCst);
                for title in [
                    "Draft title",
                    "Edited title",
                    "Owner title during first turn",
                ] {
                    let mut current = store.get_agent(&id).await.unwrap().unwrap();
                    let revision = current.revision;
                    current.revision += 1;
                    current.title = Some(title.into());
                    store.save_agent(revision, current).await.unwrap();
                }
                Ok(())
            }
        }
    });
    let _updates = harness.replace_input(&ready, fence, input);
    let id = &original.envelope.command_id;
    for holder in ["initial-command-worker", "replacement-command-worker"] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(&harness, holder).await;
        worker.run_scheduled(id).await.unwrap();
    }
    let current = harness.stored(&ready.id).await;
    assert_eq!(
        current.title.as_deref(),
        Some("Owner title during first turn")
    );
    let completed = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(completed.receipt, original);
    assert!(completed.work.lease.is_none());
    assert_eq!(
        completed.work.dispatch.unwrap().turn_sequence,
        current.conversation.active_turn.unwrap()
    );
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn expired_command_claim_cannot_release_its_successor_across_timestamp_boundary() {
    let (harness, ready, original, _) = memory_ready_first_message("Run once").await;
    let request = |holder: &str, at: SystemTime| CommandClaimRequest {
        agent_id: ready.id.clone(),
        holder: holder.into(),
        now: rfc3339_at(at),
        expires_at: rfc3339_at(at + Duration::from_secs(30)),
    };
    let old = harness
        .store
        .claim_next_command(request("expired-worker", harness.now))
        .await
        .unwrap()
        .unwrap();
    let renewed_at = harness.now + Duration::from_secs(31);
    let current = harness
        .store
        .claim_next_command(request("successor", renewed_at))
        .await
        .unwrap()
        .unwrap();
    let old_lease = old.work.lease.as_ref().unwrap();
    let current_lease = current.work.lease.as_ref().unwrap();
    assert_ne!(old_lease.claim, current_lease.claim);
    assert_eq!(old.receipt, original);
    assert_eq!(current.receipt, original);
    assert_eq!(
        harness
            .store
            .release_command_claim(&old_lease.claim, rfc3339_at(renewed_at))
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    assert_eq!(
        harness
            .store
            .get_command(&original.envelope.command_id)
            .await
            .unwrap()
            .unwrap(),
        current
    );
    assert_eq!(harness.stored(&ready.id).await, ready);
}

pub(super) async fn preempt_ready_replay() {
    use layer2_core::ids::AgentCommandId;

    for control in [StartupControl::Stop, StartupControl::Delete] {
        for before_readback in [true, false] {
            let LostReadyReply {
                mut fixture,
                agent,
                lease,
                original,
            } = lose_ready_commit_reply(true, before_readback.then_some(control)).await;
            if !before_readback {
                assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
                let ready = fixture.harness.stored(&agent.id).await;
                control.admit(&fixture, &ready).await;
            }
            let successor = fixture.admitted_lease(&agent.id).await;
            assert_ne!(successor.op_id, lease.op_id);
            assert!(successor.op_fence > lease.op_fence);
            let command = fixture.command(&agent).await.unwrap();
            assert_eq!(command.get("_id"), original.get("_id"));
            let id = AgentCommandId(command.get_str("_id").unwrap().to_owned());
            let worker = super::sdk_conformance_tests::command_worker_for_startup(
                &fixture.harness,
                "preempted-first-command-worker",
            )
            .await;
            let authority = fixture.authority(&agent).await;
            authority
                .run(worker.run_scheduled(&id))
                .await
                .unwrap()
                .unwrap();
            assert!(fixture.wake.is_empty());
            assert!(
                fixture.harness.backend.prompt_acceptances().is_empty(),
                "{control:?} preemption sent a prompt"
            );
            fixture.database.drop().await.unwrap();
        }
    }
}

pub(super) async fn ready_commit_reply_loss(recover_attachment: bool) {
    let LostReadyReply {
        mut fixture,
        agent,
        lease,
        original,
    } = lose_ready_commit_reply(!recover_attachment, None).await;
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
    assert!(fixture.wake.is_empty());
    let snapshot = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    assert_eq!(snapshot.worktrees.len(), 1);
    let command_id = layer2_core::ids::AgentCommandId(retained.get_str("_id").unwrap().to_owned());
    let authority = fixture.authority(&agent).await;
    startup_witness_rejects_changed_origin(&fixture, &agent, &lease, &authority).await;
    if recover_attachment {
        super::first_message_cases::recover_startup_attachment(
            &mut fixture,
            &ready,
            &authority,
            &command_id,
        )
        .await;
    } else {
        let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
        let prompt = layer3_adapter::PromptIdentity::new(
            ready.conversation.conversation_id.as_deref().unwrap(),
            ready.conversation.runtime_generation.unwrap(),
            ready.conversation.last_seq.checked_add(2).unwrap(),
        );
        fixture.harness.backend.lose_next_prompt_acknowledgement(
            &fixture.harness.runtime,
            &slot,
            &prompt,
        );
    }
    for holder in [
        "original-first-command-worker",
        "replacement-first-command-worker",
    ] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(&fixture.harness, holder)
                .await;
        authority
            .run(worker.run_scheduled(&command_id))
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
    let operation = current.conversation.operation.as_ref().unwrap();
    assert_eq!(
        operation.state,
        layer2_core::sandbox::AgentOperationDelivery::RecoveryRequired,
        "the accepted native prompt lost its separate acknowledgement"
    );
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
    assert_eq!(
        prompt.conversation_id,
        layer3_adapter::ConversationId::new(conversation.as_str())
    );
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

async fn startup_witness_rejects_changed_origin(
    fixture: &Fixture,
    admitted: &Agent,
    lease: &ActiveOpLease,
    authority: &layer2_core::agent_ownership::Authority,
) {
    use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};
    use mongodb::bson;

    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": admitted.id.as_str()};
    let row = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let witness = row.get_document("startup_ready_receipt").unwrap();
    let proof: AgentStartupReady =
        bson::deserialize_from_document(witness.get_document("proof").unwrap().clone()).unwrap();
    let mut lease = lease.clone();
    lease.owner_member.clone_from(&authority.token.instance_id);
    let store = &fixture.harness.store;
    let claim = AgentStartupClaim {
        lease,
        receiver_epoch: Some(authority.token.epoch),
        agent: admitted.clone(),
        sandbox: store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap(),
        sandbox_fence: None,
        workspace: store
            .get_workspace(&admitted.workspace_id)
            .await
            .unwrap()
            .unwrap(),
        workspace_fence: None,
        worktree: bson::deserialize_from_document(
            witness.get_document("worktree_source").unwrap().clone(),
        )
        .unwrap(),
        first_command: bson::deserialize_from_bson(witness.get("first_command").unwrap().clone())
            .unwrap(),
        first_command_hold: bson::deserialize_from_bson(
            witness.get("first_command_hold").unwrap().clone(),
        )
        .unwrap(),
    };
    assert!(store
        .read_runtime_attachment(&authority.token, Some((&claim, &proof)))
        .await
        .unwrap()
        .is_some());
    let origin = witness.get_document("open_provenance").unwrap();
    let wrong_boot = if origin
        .get_document("runtime")
        .unwrap()
        .get_str("boot_id")
        .unwrap()
        == "a".repeat(32)
    {
        "b".repeat(32)
    } else {
        "a".repeat(32)
    };
    for (field, changed) in [
        (
            "startup_ready_receipt.open_provenance.runtime.boot_id",
            bson::Bson::String(wrong_boot),
        ),
        (
            "startup_ready_receipt.open_request_sha256",
            bson::Bson::String("0".repeat(64)),
        ),
        (
            "startup_ready_receipt.originating_fence",
            bson::Bson::Int64(0),
        ),
    ] {
        agents
            .update_one(filter.clone(), doc! {"$set": {field: changed}})
            .await
            .unwrap();
        assert!(
            store
                .read_runtime_attachment(&authority.token, Some((&claim, &proof)))
                .await
                .unwrap()
                .is_none(),
            "accepted changed {field}"
        );
        agents
            .update_one(
                filter.clone(),
                doc! {"$set": {"startup_ready_receipt": witness.clone()}},
            )
            .await
            .unwrap();
    }
    assert!(fixture.wake.is_empty());
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
}

type CommitTrace = Arc<Mutex<Vec<(Document, i64)>>>;

struct ReadbackPause {
    entered: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

fn trace_startup_commits(
    trace: CommitTrace,
    readback: Arc<Mutex<Option<ReadbackPause>>>,
) -> mongodb::event::EventHandler<mongodb::event::command::CommandEvent> {
    use mongodb::event::{command::CommandEvent, EventHandler};

    EventHandler::callback(move |event| {
        let CommandEvent::Started(started) = event else {
            return;
        };
        if started.command_name == "commitTransaction" {
            trace.lock().unwrap().push((
                started.command.get_document("lsid").unwrap().clone(),
                started.command.get_i64("txnNumber").unwrap(),
            ));
        } else if started.command_name == "find"
            && started.command.get_str("find").ok() == Some("agents")
            && started.command.get_bool("startTransaction").ok() == Some(true)
            && !trace.lock().unwrap().is_empty()
        {
            let pause = readback.lock().unwrap().take();
            if let Some(ReadbackPause { entered, release }) = pause {
                // The Mongo client emits Started immediately before sending the
                // command. A blocking section lets the test inspect the commit
                // from another task while keeping this read off the wire.
                tokio::task::block_in_place(move || {
                    if entered.send(()).is_ok() {
                        release
                            .recv_timeout(Duration::from_secs(10))
                            .expect("release the paused Phase C readback");
                    }
                });
            }
        }
    })
}

struct LostReadyReply {
    fixture: Fixture,
    agent: Agent,
    lease: ActiveOpLease,
    original: Document,
}

pub(super) async fn startup_hold(fixture: &Fixture, agent: &Agent) -> Option<Document> {
    let collection = fixture
        .database
        .collection::<Document>("model_budget_reservations");
    let filter = doc! {"record.agent_id": agent.id.as_str(), "_id": {"$regex": "^command:"}};
    assert!(collection.count_documents(filter.clone()).await.unwrap() <= 1);
    collection.find_one(filter).await.unwrap()
}

async fn lose_ready_commit_reply(
    pause_readback: bool,
    preempt: Option<StartupControl>,
) -> LostReadyReply {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let app = format!("cma-startup-commit-reply-{}", uuid::Uuid::new_v4().simple());
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let commits = CommitTrace::default();
    let readback = Arc::new(Mutex::new(None));
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(trace_startup_commits(commits.clone(), readback.clone()));
    let fixture = Arc::new(Fixture::new(Client::with_options(options).unwrap()).await);
    if pause_readback {
        super::first_message_cases::enable_startup_budget(&fixture.database).await;
    }
    let agent = fixture
        .harness
        .admit_with_first_message("ready-replay", Vec::new(), Some("Run once"))
        .await;
    let original = fixture.command(&agent).await.unwrap();
    let hold = startup_hold(&fixture, &agent).await;
    if pause_readback {
        let id = original.get_str("_id").unwrap();
        assert_eq!(
            hold.as_ref().unwrap().get_str("_id").unwrap(),
            format!("command:{id}")
        );
    }
    let lease = fixture.admitted_lease(&agent.id).await;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release_open) = fixture
        .harness
        .backend
        .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
    let mut attempt = tokio::spawn({
        let fixture = fixture.clone();
        let id = agent.id.clone();
        async move { fixture.run_startup(&id).await }
    });
    let (entered, paused) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let disable_failpoint = || async {
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap()
    };
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            settled = settled => settled.expect("runtime has committed the original Open"),
            finished = &mut attempt => panic!("worker reached {finished:?} before Open reply"),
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
        if pause_readback {
            *readback.lock().unwrap() = Some(ReadbackPause {
                entered,
                release: resume,
            });
        }
        release_open.send(()).unwrap();
        let disarmed = if pause_readback {
            paused.await.expect("Phase C exact readback must start");
            let disarmed = disable_failpoint().await;
            let durable = fixture.harness.stored(&agent.id).await;
            assert_eq!(durable.status, AgentStatus::Ready);
            assert_eq!(startup_hold(&fixture, &agent).await, hold);
            assert!(fixture.wake.is_empty());
            assert!(fixture.harness.backend.prompt_acceptances().is_empty());
            if let Some(control) = preempt {
                control.admit(&fixture, &durable).await;
            }
            release.send(()).unwrap();
            Some(disarmed)
        } else {
            None
        };
        (armed, disarmed, (&mut attempt).await.unwrap())
    })
    .await;
    let (armed, disarmed, outcome) = match result {
        Ok(result) => result,
        Err(error) => {
            attempt.abort();
            disable_failpoint().await;
            panic!("bounded scoped startup reply recovery: {error}");
        }
    };
    let disarmed = match disarmed {
        Some(disarmed) => disarmed,
        None => disable_failpoint().await,
    };
    use crate::sandbox::agent_worker::ScheduleOutcome;
    assert_eq!(
        outcome,
        if preempt.is_some() {
            ScheduleOutcome::Idle
        } else {
            ScheduleOutcome::Completed
        }
    );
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
    let fixture = Arc::try_unwrap(fixture)
        .ok()
        .expect("startup task has exited");
    LostReadyReply {
        fixture,
        agent,
        lease,
        original,
    }
}

pub(super) async fn unconfirmed_ready_stays_in_recovery() {
    use layer2_core::sandbox::store::SandboxStoreError;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    for unknown_commit in [false, true] {
        let app = format!("cma-unconfirmed-ready-{}", uuid::Uuid::new_v4().simple());
        let commits = Arc::new(Mutex::new(Vec::new()));
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        options.command_event_handler =
            Some(trace_startup_commits(commits.clone(), Arc::default()));
        let fixture = Fixture::new(Client::with_options(options).unwrap()).await;
        let agent = fixture
            .harness
            .admit_with_first_message(
                "unconfirmed-ready",
                Vec::new(),
                Some("Preserve this prompt"),
            )
            .await;
        let command = fixture.command(&agent).await.unwrap();
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture
            .harness
            .backend
            .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
        let (mongo_command, label) = if unknown_commit {
            ("commitTransaction", "UnknownTransactionCommitResult")
        } else {
            ("update", "TransientTransactionError")
        };
        let result = tokio::time::timeout(Duration::from_secs(15), async {
            let attempt = fixture.try_run_startup_if_due(&agent.id);
            tokio::pin!(attempt);
            tokio::select! {
                settled = settled => settled.expect("native Open must settle"),
                finished = &mut attempt => panic!("startup finished before Open reply: {finished:?}"),
            }
            commits.lock().unwrap().clear();
            // An errorCode prevents command execution. In the commit case the
            // driver still has only an ambiguous response and must use readback.
            admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": {"times": 64_i32},
                    "data": {"failCommands": [mongo_command], "appName": &app,
                        "errorCode": 112_i32, "errorLabels": [label]},
                })
                .await
                .unwrap();
            release.send(()).unwrap();
            attempt.await
        })
        .await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        let error = result
            .expect("bounded publication recovery")
            .expect_err("the startup cannot publish from an unconfirmed Phase C");
        assert!(matches!(
            error.into_compatibility(),
            SandboxStoreError::Unavailable(reason)
                if reason == "Agent startup publication was not confirmed"
        ));
        let commit_trace = std::mem::take(&mut *commits.lock().unwrap());
        if unknown_commit {
            assert!(commit_trace.len() >= 2);
            assert!(commit_trace.iter().all(|commit| commit == &commit_trace[0]));
        } else {
            assert!(commit_trace.is_empty());
        }
        let stored = fixture.harness.stored(&agent.id).await;
        assert_eq!(stored.status, AgentStatus::Starting);
        assert!(stored.conversation.conversation_id.is_none());
        assert_eq!(fixture.command(&agent).await.unwrap(), command);
        assert_eq!(fixture.admitted_lease(&agent.id).await.op_id, lease.op_id);
        assert!(fixture.wake.is_empty());
        assert!(fixture.harness.backend.prompt_acceptances().is_empty());
        fixture.database.drop().await.unwrap();
    }
}
