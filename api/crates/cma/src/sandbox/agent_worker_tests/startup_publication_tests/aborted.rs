use super::super::first_message_contention_tests::{scoped_startup::Fixture, StartupControl};
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::{doc, Document};
use mongodb::{options::ClientOptions, Client};

#[tokio::test]
async fn unchanged_agent_after_aborted_publication_reuses_its_open_identity() {
    use crate::sandbox::agent_worker_tests::startup_scheduling_tests::{
        claim_memory_startup, memory_startup_receipt,
    };
    use layer2_core::sandbox::store::AgentStartupPublication;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let current = harness.admit("aborted-publication-reuse", Vec::new()).await;
    let claim = claim_memory_startup(&harness, &current).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    let pending = harness.stored(&current.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert_eq!(
        harness.store.startup_custody(&claim, None).await.unwrap(),
        Some(claim.lease.clone())
    );
    assert!(pending.conversation.conversation_id.is_none());
    let repeated = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(proof, repeated);
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now()),)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = harness.stored(&current.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(snapshot.homes.len(), 1);
    assert_eq!(snapshot.agents.len(), 1);
}

#[tokio::test]
async fn unchanged_agent_conflicts_remain_bounded_without_releasing_claim() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Err::<(), _>(SandboxStoreError::Conflict))
        })
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert_eq!(harness.stored(&current.id).await, current);
}

#[tokio::test]
async fn unchanged_agent_conflict_still_checks_parent_retirement() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |_, at| {
            calls.fetch_add(1, Ordering::SeqCst);
            let store = harness.store.clone();
            let mut retired = parent.clone();
            async move {
                let expected = retired.revision;
                let admitted_ms = i64::try_from(
                    at.duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_millis(),
                )
                .unwrap();
                let lease = ActiveOpLease::successor(
                    retired.operation_lease(),
                    format!("retire:{}", retired.id),
                    MajorOpKind::RetireSandbox,
                    "retirement-fixture".into(),
                    admitted_ms,
                )
                .unwrap();
                retired.begin_retirement(rfc3339_at(at), lease).unwrap();
                store.save_sandbox(expected, retired).await.unwrap();
                Err::<(), _>(SandboxStoreError::Conflict)
            }
        })
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(harness.stored(&current.id).await, current);
}

#[tokio::test(start_paused = true)]
async fn startup_publication_checks_expiry_before_first_attempt_and_after_conflict() {
    for expires_during_conflict in [false, true] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let (current, parent) = claimed_startup(&harness).await;
        let calls = AtomicUsize::new(0);
        let now = if expires_during_conflict {
            harness.now
        } else {
            harness.now + Duration::from_secs(30)
        };
        let result = harness
            .worker
            .retry_startup_publication(current.clone(), &parent, now, |mut candidate, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                let store = harness.store.clone();
                async move {
                    let revision = candidate.revision;
                    candidate.revision += 1;
                    candidate.title = Some("Owner title".into());
                    store.save_agent(revision, candidate).await.unwrap();
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Err::<(), _>(SandboxStoreError::Conflict)
                }
            })
            .await;
        assert!(matches!(result, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(expires_during_conflict)
        );
        let after = harness.stored(&current.id).await;
        assert_eq!(after.work, current.work);
        assert!(after.work.receipts.is_empty());
    }
}

#[tokio::test]
async fn startup_publication_bounds_metadata_retries_without_releasing_lease() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |mut candidate, _| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            let store = harness.store.clone();
            async move {
                let revision = candidate.revision;
                candidate.revision += 1;
                candidate.title = Some(format!("Owner title {attempt}"));
                store.save_agent(revision, candidate).await.unwrap();
                Err::<(), _>(SandboxStoreError::Conflict)
            }
        })
        .await;
    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert_eq!(harness.stored(&current.id).await.work, current.work);
}

#[tokio::test]
async fn startup_publication_does_not_retry_ambiguous_or_nonrevision_failures() {
    for error in [
        SandboxStoreError::Unavailable("unknown commit".into()),
        SandboxStoreError::SequenceConflict,
        SandboxStoreError::NotFound,
        SandboxStoreError::Corrupt("invalid log".into()),
    ] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let (current, parent) = claimed_startup(&harness).await;
        let expected = error.to_string();
        let mut error = Some(error);
        let result = harness
            .worker
            .retry_startup_publication(current.clone(), &parent, harness.now, |_, _| {
                std::future::ready(Err::<(), _>(
                    error
                        .take()
                        .expect("must not repeat an uncertain publication"),
                ))
            })
            .await;
        assert_eq!(result.unwrap_err().to_string(), expected);
        assert_eq!(harness.stored(&current.id).await, current);
    }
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
        let command = &started.command;
        let transaction = || {
            (
                command.get_document("lsid").unwrap().clone(),
                command.get_i64("txnNumber").unwrap(),
            )
        };
        if started.command_name == "commitTransaction" {
            trace.lock().unwrap().push(transaction());
            return;
        }
        let mut pending = readback.lock().unwrap();
        let Some(pause) = pending.as_mut() else {
            return;
        };
        if writes_ready_receipt(command, pause) {
            pause.ready_transaction = Some(transaction());
        } else if command.get_str("find").ok() == Some("agents")
            && command.get_str("comment").ok() == Some("lifecycle.read_fence")
            && command.get_bool("startTransaction").ok() == Some(true)
            && command
                .get_document("filter")
                .and_then(|filter| filter.get_str("_id"))
                .ok()
                == Some(pause.agent_id.as_str())
            && pause
                .ready_transaction
                .as_ref()
                .is_some_and(|ready| trace.lock().unwrap().last() == Some(ready))
        {
            let pause = pending.take();
            drop(pending);
            if let Some(ReadbackPause {
                entered, release, ..
            }) = pause
            {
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

pub(in crate::sandbox::agent_worker_tests) struct LostReadyReply {
    pub(in crate::sandbox::agent_worker_tests) fixture: Fixture,
    pub(in crate::sandbox::agent_worker_tests) agent: Agent,
    pub(in crate::sandbox::agent_worker_tests) lease: ActiveOpLease,
    pub(in crate::sandbox::agent_worker_tests) original: Document,
}

pub(in crate::sandbox::agent_worker_tests) async fn startup_hold(
    fixture: &Fixture,
    agent: &Agent,
) -> Option<Document> {
    let collection = fixture
        .database
        .collection::<Document>("model_budget_reservations");
    let filter = doc! {"record.agent_id": agent.id.as_str(), "_id": {"$regex": "^command:"}};
    assert!(collection.count_documents(filter.clone()).await.unwrap() <= 1);
    collection.find_one(filter).await.unwrap()
}

pub(in crate::sandbox::agent_worker_tests) async fn lose_ready_commit_reply(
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
        super::super::first_message_cases::enable_startup_budget(&fixture.database).await;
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
                agent_id: agent.id.clone(),
                fence: i64::try_from(lease.op_fence).unwrap(),
                ready_transaction: None,
                entered,
                release: resume,
            });
        }
        release_open.send(()).unwrap();
        let disarmed = if pause_readback {
            tokio::select! {
                paused = paused => paused.expect("Phase C exact readback must start"),
                finished = &mut attempt => panic!("startup reached {finished:?} before Ready readback"),
            }
            let disarmed = disable_failpoint().await;
            wait_for_majority_ready(&fixture.database, &agent.id).await;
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

pub(in crate::sandbox::agent_worker_tests) async fn unconfirmed_ready_stays_in_recovery() {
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
