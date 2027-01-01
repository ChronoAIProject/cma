use cma_conversation_service::agent_command_worker::{AgentCommandExecution, AgentCommandWorker};
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use layer2_core::agent_ownership::{
    execution_owner, Member, OwnershipCoordinator, OwnershipStore, OwnershipToken, PROTOCOL_VERSION,
};
use tokio::sync::{mpsc, oneshot, watch, Notify};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn idle_command_discovery_wake_reaches_mongo_and_remote_commits_use_fallback() {
    for (paced, local) in [(false, true), (true, true), (true, false)] {
        let (client, name) = database("command_discovery_wake").await;
        let (mut store, agent, parent, execution, _, _) = composed_with_history(
            &client,
            &name,
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            active_sandbox("sbx_commands"),
            Some((200, false)),
        )
        .await;
        let wake = paced.then(|| Arc::new(Notify::new()));
        Arc::make_mut(&mut store).agent_command_admitted = wake.clone();
        let mut writer = (*store).clone();
        if !local {
            writer.agent_command_admitted = None;
        }
        let worker = AgentCommandWorker::new(store, execution, "discovery-wake".into()).unwrap();
        let (observed, mut scans) = mpsc::channel(16);
        let (shutdown, signal) = watch::channel(false);
        let scheduler = crate::commands::CommandScheduler::new(worker)
            .with_idle_discovery_pacing(wake)
            .observe_discovery(observed, None)
            .spawn(signal);
        let first = tokio::time::timeout(Duration::from_secs(2), scans.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(first.is_empty());
        let request = live_request(&agent, &parent, "command-discovery-wake");
        let id = request.envelope.command_id.clone();
        assert!(matches!(
            writer.reserve_command(request).await.unwrap(),
            CommandReservationResult::Created(_)
        ));
        let committed = tokio::time::Instant::now();
        let bound = Duration::from_secs(if local { 2 } else { 7 });
        tokio::time::timeout(bound, async {
            while !scans.recv().await.unwrap().contains(&id) {}
        })
        .await
        .expect("command appears in discovery");
        println!(
            "COMMAND_DISCOVERY paced={paced} local={local} wake_ms={:.3}",
            committed.elapsed().as_secs_f64() * 1e3
        );
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
        client.database(&name).drop().await.unwrap();
    }
}

pub(in crate::store::sandbox_mongo_integration_tests::command_ledger_tests) async fn replica(
    store: &MongoSandboxStore,
    instance: &str,
    capacity: u32,
) -> (Arc<MongoSandboxStore>, Arc<OwnershipCoordinator>) {
    let store = Arc::new(
        store
            .clone()
            .enable_agent_ownership(instance.into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: instance.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: capacity,
        },
    )
    .await
    .unwrap();
    (store, coordinator)
}

#[derive(Default)]
struct ScopedControl(Mutex<Vec<(AgentCommandId, OwnershipToken)>>);

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn command_page_observes_foreign_leases_once_and_falls_back_on_uncertain_owners() {
    use crate::store::agent_ownership::OWNERS;
    let name = format!("cma_command_owner_{}", uuid::Uuid::new_v4().simple());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if let Ok(collection) = event.command.get_str(&event.command_name) {
                if matches!(collection, "agent_commands" | OWNERS) {
                    seen.lock()
                        .unwrap()
                        .push((event.command_name, collection.to_owned()));
                }
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let (initial, agent, parent) = fixture(&name, &client).await;
    let (writer, first) = replica(&initial, "writer", 1).await;
    let held = first.acquire(&agent.id).await.unwrap().unwrap();
    let (reader, second) = replica(&initial, "reader", 1).await;
    let worker = AgentCommandWorker::new(reader, Arc::new(ScopedControl::default()), "peer".into())
        .unwrap()
        .with_ownership(Some(second.clone()));
    for key in ["one", "two"] {
        let mut request = live_request(&agent, &parent, key);
        request.queue_capacity = 2;
        record(writer.reserve_command(request).await.unwrap());
    }
    let page = PageRequest::new(1, None).unwrap();
    calls.lock().unwrap().clear();
    let scanned = worker.discover_scheduled(&page).await.unwrap().page;
    assert!(scanned.items.is_empty());
    assert!(scanned.next.is_some());
    assert_eq!(
        *calls.lock().unwrap(),
        vec![("aggregate".to_owned(), "agent_commands".to_owned())]
    );

    let owners = client
        .database(&name)
        .collection::<mongodb::bson::Document>(OWNERS);
    let filter = doc! {"_id": agent.id.as_str()};
    let original = owners.find_one(filter.clone()).await.unwrap().unwrap();
    for update in [
        doc! {"epoch": 0_i64},
        doc! {"expires_at": mongodb::bson::DateTime::from_millis(0)},
        doc! {"protocol": -1_i64},
    ] {
        owners
            .update_one(filter.clone(), doc! {"$set": update})
            .await
            .unwrap();
        let fallback = worker.discover_scheduled(&page).await.unwrap().page;
        assert_eq!(fallback.items.len(), 1);
        assert_eq!(fallback.next, scanned.next);
        owners
            .replace_one(filter.clone(), original.clone())
            .await
            .unwrap();
    }
    first.handoff(&held, async { Ok(()) }).await.unwrap();
    assert_eq!(
        worker
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        1
    );
    let current = second.acquire(&agent.id).await.unwrap().unwrap();
    assert!(current.token.epoch > held.token.epoch);
    assert_eq!(
        worker
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        1
    );
    let bad = scanned.next.unwrap();
    writer
        .agent_commands
        .update_one(
            doc! {"_id": &bad},
            doc! {"$set": {"record.receipt.envelope.request_fingerprint": "invalid"}},
        )
        .await
        .unwrap();
    let skipped = worker.discover_scheduled(&page).await.unwrap().page;
    assert!(skipped.items.is_empty());
    assert_eq!(skipped.next.as_ref(), Some(&bad));
    let resumed = worker.discover_scheduled(&page).await.unwrap().page;
    assert_eq!(resumed.items.len(), 1);
    assert!(resumed.next.is_none());
    client.database(&name).drop().await.unwrap();
}

#[async_trait::async_trait]
impl AgentCommandExecution for ScopedControl {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }

    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        panic!("an active Cancel can be claimed directly")
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        assert_eq!(command.receipt.envelope.command, AgentCommand::Interrupt);
        self.0.lock().unwrap().push((
            command.receipt.envelope.command_id.clone(),
            execution_owner().expect("Cancel runs under the acquired owner epoch"),
        ));
        CommandAttempt::Reject(CommandFailureCode::AgentUnavailable)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn periodic_tick_recovers_a_committed_cancel_without_a_wake_after_handoff() {
    cancel_after_handoff(false, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn new_owner_picks_up_committed_interrupt_while_ordinary_scan_is_stalled_without_a_wake() {
    cancel_after_handoff(true, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cancel_wake_reaches_the_current_owner_before_a_stalled_scan_or_tick() {
    cancel_after_handoff(true, Some(Wake::Local)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn remote_commit_wakes_the_current_owner_while_ordinary_scan_is_stalled() {
    cancel_after_handoff(true, Some(Wake::Remote)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn remote_commit_reaches_idle_owner_before_its_next_ordinary_scan_completes() {
    cancel_after_handoff(true, Some(Wake::RemoteIdle)).await;
}

#[derive(Debug)]
enum Wake {
    Local,
    Remote,
    RemoteIdle,
}

async fn cancel_after_handoff(stalled: bool, wake: Option<Wake>) {
    let (client, name) = database("cancel_wake_handoff").await;
    let (store, mut agent, parent, _, _, _) = composed(&client, &name).await;
    agent.status = AgentStatus::Working;
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
    ]);
    agent.conversation.active_turn = Some(1);
    store
        .agents
        .replace_one(
            doc! { "_id": agent.id.as_str() },
            crate::store::agents::agent_document(&agent).unwrap(),
        )
        .await
        .unwrap();

    let (old_store, first) = replica(&store, "first-cancel-manager", 1).await;
    let first_authority = first.acquire(&agent.id).await.unwrap().unwrap();
    let (store, second) = replica(&store, "successor-cancel-manager", 1).await;
    let execution = Arc::new(ScopedControl::default());
    let old_worker = AgentCommandWorker::new(
        old_store.clone(),
        execution.clone(),
        "old-cancel-worker".into(),
    )
    .unwrap()
    .with_ownership(Some(first.clone()));
    let (old_observed, mut old_scans) = mpsc::channel(1);
    let mut old_scheduler = crate::commands::CommandScheduler::new(old_worker.clone())
        .observe_discovery(old_observed, None)
        .driven();
    old_scheduler.poll().await;
    assert!(old_scans.try_recv().unwrap().is_empty());

    let worker = AgentCommandWorker::new(store.clone(), execution.clone(), "cancel-worker".into())
        .unwrap()
        .with_ownership(Some(second.clone()));
    let (observed, mut scans) = mpsc::channel(8);
    let (release, first_scan_release) = oneshot::channel();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = crate::commands::CommandScheduler::new(worker);
    let scheduler = if stalled {
        scheduler.with_control_pickup(store.clone(), Some(second.clone()))
    } else {
        scheduler
    };
    let scheduler = if wake.is_some() {
        scheduler.with_test_interval(Duration::from_secs(30))
    } else {
        scheduler
    };
    let cancel = Arc::new(Notify::new());
    let committed = Arc::new(Notify::new());
    let idle = matches!(wake, Some(Wake::RemoteIdle));
    let scheduler = scheduler
        .with_cancel_wake(Some(cancel.clone()))
        .with_idle_discovery_pacing(
            matches!(wake, Some(Wake::Remote | Wake::RemoteIdle)).then(|| committed.clone()),
        )
        .observe_discovery_after_start(observed, Some(first_scan_release), idle)
        .spawn(signal);
    assert!(tokio::time::timeout(Duration::from_secs(5), scans.recv())
        .await
        .unwrap()
        .unwrap()
        .is_empty());

    // The successor holds either this empty scan or the next ordinary scan
    // started by a peer wake after the initial scan completes.
    let mut reservation = live_request(&agent, &parent, "missed-cancel-wake");
    reservation.envelope.command = AgentCommand::Interrupt;
    reservation.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    reservation.response_id = None;
    let admitted = record(old_store.reserve_command(reservation).await.unwrap());
    let id = admitted.receipt.envelope.command_id;
    assert_eq!(
        old_store
            .agent_ownership
            .as_ref()
            .unwrap()
            .owner(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .token,
        first_authority.token,
    );
    let pending = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(pending.status, AgentResponseStatus::Queued);
    assert!(pending.work.lease.is_none());
    let (page, _) = store
        .pending_interrupts(Some(vec![agent.id.to_string()]), None, 1)
        .await
        .unwrap();
    let picked = page[0].pending_interrupt.as_ref().unwrap();
    assert_eq!(picked.command, pending);
    assert_eq!(
        picked.lane,
        store.interrupt_lane(&agent.id).await.unwrap().unwrap()
    );
    assert!(execution.0.lock().unwrap().is_empty());

    first.begin_drain().await;
    // Keep the retiring scheduler alive with a real pre-handoff page. Deliver
    // that page after the successor's terminal write to exercise late pickup.
    let retiring = if stalled {
        let (observed, mut pages) = mpsc::channel(4);
        let (release, hold) = oneshot::channel();
        let task = crate::commands::CommandScheduler::new(old_worker)
            .with_control_pickup(old_store.clone(), Some(first.clone()))
            .observe_discovery(observed, Some(hold))
            .spawn(shutdown.subscribe());
        let page = tokio::time::timeout(Duration::from_secs(5), pages.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(page.as_slice(), std::slice::from_ref(&id));
        Some((release, pages, task))
    } else {
        None
    };
    first
        .handoff(&first_authority, async { Ok(()) })
        .await
        .unwrap();
    let owner = second.acquire(&agent.id).await.unwrap().unwrap();
    assert!(owner.token.epoch > first_authority.token.epoch);
    match wake {
        Some(Wake::Local) => cancel.notify_one(),
        Some(Wake::Remote | Wake::RemoteIdle) => committed.notify_one(),
        None => {}
    }
    if idle {
        // Ordinary work must still be scanned on the same wake. The gate
        // withholds its result until after the control has been dispatched.
        let _ = tokio::time::timeout(Duration::from_secs(2), scans.recv())
            .await
            .unwrap()
            .unwrap();
    }
    let mut release = Some(release);
    if !stalled {
        release.take().unwrap().send(()).unwrap();
        let discovery = tokio::time::timeout(Duration::from_secs(5), scans.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(discovery.as_slice(), std::slice::from_ref(&id));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if store
                .get_command(&id)
                .await
                .unwrap()
                .unwrap()
                .status
                .is_terminal()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    if let Some(release) = release {
        assert!(
            scans.try_recv().is_err(),
            "ordinary discovery is still held"
        );
        release.send(()).unwrap();
    }
    if wake.is_none() {
        assert!(tokio::time::timeout(Duration::from_secs(5), scans.recv())
            .await
            .unwrap()
            .unwrap()
            .is_empty());
    }
    let retiring = if let Some((release, mut pages, task)) = retiring {
        release.send(()).unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(5), pages.recv())
            .await
            .unwrap()
            .unwrap()
            .is_empty());
        Some(task)
    } else {
        None
    };
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    if let Some(task) = retiring {
        task.await.unwrap();
    }
    assert_eq!(
        execution.0.lock().unwrap().as_slice(),
        &[(id.clone(), owner.token.clone())]
    );
    eprintln!("committed_before_handoff=true wake={wake:?} old_epoch={} successor_epoch={} successor_executions=1",
        first_authority.token.epoch, owner.token.epoch);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn pending_interrupt_page_respects_owner_claim_deadline_and_cursor() {
    let (client, name) = database("pending_interrupt_page").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let later = "2090-01-01T00:00:00Z";
    let past = "2000-01-01T00:00:00Z";
    let mut rows = Vec::new();
    for (i, (kind, agent, status, deadline)) in [
        ("interrupt", "owner", "queued", later),
        ("interrupt", "owner", "queued", later),
        ("interrupt", "peer", "queued", later),
        ("message", "owner", "queued", later),
        ("interrupt", "owner", "queued", past),
        ("interrupt", "owner", "completed", later),
        ("interrupt", "owner", "queued", later),
        ("interrupt", "owner", "queued", later),
    ]
    .into_iter()
    .enumerate()
    {
        let mut work = doc! {};
        if i == 6 {
            work.insert("lease", doc! {"expires_at":later});
        }
        if i == 7 {
            work.insert("dispatch", doc! {});
        }
        let id = format!("cmd_page_{i}");
        rows.push(doc! {"_id": &id, "agent_id":agent, "agent_order": i as i64,
        "scope": &id, "key_sha256": &id, "status":status, "queue_deadline":deadline,
        "record":{"receipt":{"envelope":{"command":{"type":kind}}},"work":work}});
    }
    let mut bad_id = rows[0].clone();
    bad_id.insert("_id", 42);
    bad_id.insert("scope", "bad_id");
    bad_id.insert("agent_order", 42);
    rows.push(bad_id);
    let mut bad_agent = rows[0].clone();
    bad_agent.insert("_id", "cmd_bad_agent");
    bad_agent.insert("agent_id", 42);
    bad_agent.insert("scope", "bad_agent");
    rows.push(bad_agent);
    let mut array_agent = rows[0].clone();
    array_agent.insert("_id", "cmd_bad_array");
    array_agent.insert("agent_id", vec!["owner"]);
    array_agent.insert("scope", "array_agent");
    array_agent.insert("agent_order", 43);
    rows.push(array_agent);
    store.agent_commands.insert_many(rows).await.unwrap();
    for indexed in [false, true] {
        if indexed {
            store
                .agent_commands
                .create_index(crate::store::agent_commands::pending_interrupt_index())
                .await
                .unwrap();
        }
        let owner = || Some(vec!["owner".to_owned()]);
        let (first, next) = store.pending_interrupts(owner(), None, 1).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id.as_str(), "cmd_page_0");
        let (second, next) = store
            .pending_interrupts(owner(), Some(next.unwrap()), 1)
            .await
            .unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id.as_str(), "cmd_page_1");
        let (empty, end) = store
            .pending_interrupts(owner(), Some(next.unwrap()), 1)
            .await
            .unwrap();
        assert!(empty.is_empty() && end.is_none());
        assert!(store
            .pending_interrupts(Some(Vec::new()), None, 50)
            .await
            .unwrap()
            .0
            .is_empty());
        assert_eq!(
            store
                .pending_interrupts(None, None, 50)
                .await
                .unwrap()
                .0
                .len(),
            3
        );
    }
    // Leave the malformed rows in place ahead of two full, equal-deadline
    // pages. The cursor must traverse every valid control exactly once.
    let src = store
        .agent_commands
        .find_one(doc! {"_id":"cmd_page_0"})
        .await
        .unwrap()
        .unwrap();
    store
        .agent_commands
        .delete_many(doc! {"_id":{"$type":"string","$regex":"^cmd_page_"}})
        .await
        .unwrap();
    let mut rows = Vec::new();
    for i in 0..100 {
        let mut row = src.clone();
        let id = format!("cmd_batch_{i:03}");
        row.insert("_id", &id);
        row.insert("scope", &id);
        row.insert("agent_order", 100 + i);
        rows.push(row);
    }
    store.agent_commands.insert_many(rows).await.unwrap();
    for scope in [Some(vec!["owner".to_owned()]), None] {
        let mut cursor = None;
        for page in 0..2 {
            let (rows, next) = store
                .pending_interrupts(scope.clone(), cursor, 50)
                .await
                .unwrap();
            assert_eq!(rows.len(), 50);
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row.id.as_str(), format!("cmd_batch_{:03}", page * 50 + i));
            }
            cursor = Some(next.unwrap());
        }
        let (empty, end) = store.pending_interrupts(scope, cursor, 50).await.unwrap();
        assert!(empty.is_empty() && end.is_none());
    }
    store
        .agent_commands
        .delete_many(doc! {"_id":{"$regex":"^cmd_batch_"}})
        .await
        .unwrap();
    assert!(store
        .pending_interrupts(None, None, 50)
        .await
        .unwrap()
        .0
        .is_empty());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn backlog_chooses_one_discovery_and_zero_owners_fall_back() {
    let (client, name) = database("single_control_scan").await;
    let (store, agent, _, execution, _, _) = composed(&client, &name).await;
    let (store, owner) = replica(&store, "backlog-member", 2).await;
    let worker = AgentCommandWorker::new(store.clone(), execution, "worker".into())
        .unwrap()
        .with_ownership(Some(owner.clone()));
    for owned in [false, true] {
        if owned {
            owner.acquire(&agent.id).await.unwrap().unwrap();
        }
        crate::commands::CommandScheduler::new(worker.clone())
            .with_control_pickup(store.clone(), Some(owner.clone()))
            .assert_single_backlog_discovery(owned)
            .await;
    }
    client.database(&name).drop().await.unwrap();
}
