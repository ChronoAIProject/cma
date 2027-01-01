//! App-scoped faults reach the public admission CAS in its real transaction.
//! Each retry retains the original request revision and resource lineage.
use super::admission_fence_command;
use crate::store::{agent_ownership::MongoAgentOwnership, sandbox_mongo::MongoSandboxStore};
use layer2_core::agent_ownership::{Authority, Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Document},
    event::{
        command::{CommandEvent, CommandStartedEvent},
        EventHandler,
    },
    options::ClientOptions,
    Client,
};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[derive(Clone)]
struct Fault {
    remaining: usize,
    labels: Vec<String>,
    delay: bool,
    nth_fence: usize,
}
#[derive(Default)]
struct Trace {
    fault: Option<Fault>,
    commands: Vec<CommandStartedEvent>,
    hits: usize,
    fences_in_transaction: usize,
    injected: Vec<i32>,
    failures: Vec<(i32, i32, bool, bool)>,
}
pub(in crate::store) struct Fixture {
    pub store: MongoSandboxStore,
    pub owners: Arc<MongoAgentOwnership>,
    pub(super) admin: Client,
    pub(super) name: String,
    trace: Arc<Mutex<Trace>>,
    notified: Arc<Notify>,
    resume: Arc<Notify>,
}
pub(in crate::store) fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: format!("http://{id}:8080"),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 256,
    }
}
impl Fixture {
    pub async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("disposable failpoint Mongo required");
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("m1_leaf_fence_{suffix}");
        let database = name.clone();
        let agent_namespace = format!("{name}.agents");
        let app = format!("m1-leaf-fence-{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let notified = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let continuation = resume.clone();
        let (observed, control, notification) = (trace.clone(), admin.clone(), notified.clone());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let (observed, control, app, notification) = (
                observed.clone(),
                control.clone(),
                app.clone(),
                notification.clone(),
            );
            let continuation = continuation.clone();
            let database = database.clone();
            let agent_namespace = agent_namespace.clone();
            // Async command callbacks are detached by the driver. A synchronous
            // callback is required to arm the fault or finish takeover before
            // this exact wire command can leave the client.
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async move {
                if let CommandEvent::Failed(event) = &event {
                    let mut trace = observed.lock().unwrap();
                    if trace.injected.contains(&event.request_id) {
                        let code = match event.failure.kind.as_ref() {
                            mongodb::error::ErrorKind::Command(error) => error.code,
                            _ => -1,
                        };
                        trace.failures.push((
                            event.request_id,
                            code,
                            event.failure.contains_label("TransientTransactionError"),
                            event
                                .failure
                                .contains_label("UnknownTransactionCommitResult"),
                        ));
                    }
                    return;
                }
                let CommandEvent::Started(event) = event else {
                    return;
                };
                let fence_command = admission_fence_command(
                    &event.command, &event.db, &database, &agent_namespace,
                );
                {
                    let mut trace = observed.lock().unwrap();
                    if matches!(event.command.get_bool("startTransaction"), Ok(true)) {
                        trace.fences_in_transaction = 0;
                    }
                    if fence_command.is_some() {
                        trace.fences_in_transaction += 1;
                    }
                }
                let wait_for_takeover = matches!(event.command.get_bool("startTransaction"), Ok(true)) && observed
                    .lock()
                    .unwrap()
                    .fault
                    .as_ref()
                    .is_some_and(|f| f.delay && f.remaining == 0);
                if wait_for_takeover {
                    observed.lock().unwrap().fault.as_mut().unwrap().delay = false;
                    notification.notify_one();
                    tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        continuation.notified(),
                    )
                    .await
                    .unwrap();
                }
                let (fault, command) = {
                    let mut trace = observed.lock().unwrap();
                    trace.commands.push(event.clone());
                    let Some((command, _)) = fence_command else {
                        return;
                    };
                    let member_index = trace.fences_in_transaction;
                    let Some(fault) = trace.fault.as_mut() else {
                        return;
                    };
                    if fault.remaining == 0 || member_index != fault.nth_fence {
                        return;
                    }
                    fault.remaining -= 1;
                    let fault = fault.clone();
                    trace.hits += 1;
                    trace.injected.push(event.request_id);
                    (fault, command)
                };
                let data = doc! {"appName":app,"failCommands":[command],"errorCode":112_i32,"errorLabels":fault.labels};
                control
                    .database("admin")
                    .run_command(
                        doc! {"configureFailPoint":"failCommand","mode":{"times":1},"data":data},
                    )
                    .await
                    .unwrap();
            })
            })
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let owners = Arc::new(MongoAgentOwnership::open(&admin, &name).await.unwrap());
        Self {
            store,
            owners,
            admin,
            name,
            trace,
            notified,
            resume,
        }
    }
    pub async fn own(&mut self, id: &AgentId) -> Arc<Authority> {
        self.store = self
            .store
            .clone()
            .enable_agent_ownership("leaf-owner".into())
            .await
            .unwrap();
        OwnershipCoordinator::register(self.owners.clone(), member("leaf-owner"))
            .await
            .unwrap()
            .acquire(id)
            .await
            .unwrap()
            .unwrap()
    }
    pub fn arm(&self, failures: usize, labels: &[&str], delay: bool, nth_fence: usize) {
        let mut t = self.trace.lock().unwrap();
        t.commands.clear();
        t.hits = 0;
        t.fences_in_transaction = 0;
        t.injected.clear();
        t.failures.clear();
        t.fault = Some(Fault {
            remaining: failures,
            labels: labels.iter().map(|s| s.to_string()).collect(),
            delay,
            nth_fence,
        });
    }
    pub async fn takeover(&self, old: &Authority) {
        tokio::time::timeout(std::time::Duration::from_secs(5), self.notified.notified())
            .await
            .unwrap();
        // Public admission uses the original resource revision, not a runtime
        // ownership token. Advance that revision before its fresh snapshot.
        let changed = self
            .admin
            .database(&self.name)
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": old.token.agent_id.as_str()},
                doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
            )
            .await
            .unwrap();
        assert_eq!(changed.matched_count, 1);
        assert!(old.is_current());
        self.resume.notify_one();
    }
    pub async fn clear(&self) -> (usize, Vec<CommandStartedEvent>, Vec<(i32, i32, bool, bool)>) {
        self.trace.lock().unwrap().fault = None;
        self.admin
            .database("admin")
            .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
            .await
            .unwrap();
        let t = self.trace.lock().unwrap();
        (t.hits, t.commands.clone(), t.failures.clone())
    }
    pub async fn cleanup(self) {
        self.admin.database(&self.name).drop().await.unwrap();
        // Drain endSessions before Tokio tears down the pool workers.
        self.store.client.shutdown().await;
        self.admin.shutdown().await;
    }

    pub async fn release_park(&self, id: &str) {
        use crate::store::agent_commands::reconcile_park::recovery;
        let db = self.admin.database(&self.name);
        let inspection = recovery::run(&self.admin, &db, id, None).await.unwrap();
        let token = inspection["retry_token"].as_str().unwrap();
        let result = recovery::run(&self.admin, &db, id, Some(token))
            .await
            .unwrap();
        assert_eq!(result["requeued"], true);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_persists_recheck_disposition() {
    use super::{discovered, pair, retry_after_missing_lane, seed_predecessor_park};
    use crate::store::agent_commands::reconcile_park::{
        assert_stale_predecessor_park_is_fenced, Reason,
    };
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;
    use layer2_core::sandbox::{
        agent_io::{
            AgentCommandStore, AgentCommandWorkerStore, AgentResponseStatus, CommandFailureCode,
        },
        AgentOperationDelivery,
    };
    use mongodb::bson::DateTime;

    for reason in [
        Reason::MissingEvidence,
        Reason::MissingLane,
        Reason::InvalidEvidence,
        Reason::InvalidFold,
    ] {
        let f = Fixture::new().await;
        let store = &f.store;
        let (prior, control) = pair::dispatch_targeted_interrupt(store).await;
        pair::finish_naturally(
            store,
            &prior,
            false,
            Some(AgentOperationDelivery::PreWriteFailed),
        )
        .await;
        let id = &control.binding.command_id;
        let filter = doc! {"_id": id.as_str()};
        let pending = store.get_command(id).await.unwrap().unwrap();
        let old = seed_predecessor_park(store, &pending, "stop_response_turn_changed").await;
        if matches!(reason, Reason::InvalidFold) {
            retry_after_missing_lane(store, &pending).await;
        }
        let dispatch = pending.work.dispatch.as_ref().unwrap();
        let lane_filter = doc! {"_id": prior.id.as_str()};
        let source_filter = doc! {"_id": control.binding.response_command_id.as_str()};
        let budget = doc! {"_id": crate::store::budget::turn_key(&prior, control.binding.turn_sequence),
        "record": {"reservation": {"settled": false}}};
        store.model_budget.insert_one(&budget).await.unwrap();
        let snapshot = async || {
            let mut lane = store
                .agent_command_orders
                .find_one(lane_filter.clone())
                .await
                .unwrap();
            if let Some(lane) = &mut lane {
                lane.remove("command_reconciliation_fence");
            }
            [
                store
                    .agent_commands
                    .find_one(source_filter.clone())
                    .await
                    .unwrap(),
                lane,
                store
                    .model_budget
                    .find_one(doc! {"_id": &budget["_id"]})
                    .await
                    .unwrap(),
            ]
        };

        let saved = match reason {
            Reason::MissingEvidence => store.agent_log.find_one_and_delete(doc! {
                "agent_id": prior.id.as_str(), "seq": i64::try_from(dispatch.operation_sequence + 1).unwrap()
            }).await.unwrap().unwrap(),
            Reason::MissingLane => store.agent_command_orders.find_one_and_delete(lane_filter.clone())
                .await.unwrap().unwrap(),
            Reason::InvalidEvidence => {
                let mut entry = store.agent_log.find_one(doc! {
                    "agent_id": prior.id.as_str(), "seq": i64::try_from(dispatch.operation_sequence).unwrap()
                }).await.unwrap().unwrap();
                let original = entry.clone();
                // The projected record remains readable but contradicts the dispatch timestamp.
                let at = "2021-01-01T00:00:00Z";
                entry.insert("appended_at", at);
                entry.get_document_mut("record").unwrap().insert("appended_at", at);
                store.agent_log.replace_one(doc! {"_id": &original["_id"]}, entry).await.unwrap();
                original
            }
            Reason::InvalidFold => store.agent_commands.find_one_and_update(filter.clone(), doc! {
                "$set": {"record.work.observation": {"delivery": "dispatch_fenced", "event_cursor": i64::try_from(prior.conversation.last_seq + 10).unwrap()}}
            }).await.unwrap().unwrap(),
            _ => unreachable!(),
        };
        let before = snapshot().await;
        let predecessor = store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(discovered(store, &pending).await);
        let current = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(store.reconcile_command(id).await.unwrap(), current);
        for _ in 0..2 {
            assert!(!discovered(store, &pending).await);
        }
        let row = store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let mut expected = predecessor.clone();
        expected.insert(FIELD, &row[FIELD]);
        assert_eq!(row, expected);
        let marker = row.get_document(FIELD).unwrap();
        assert_eq!(marker.get_str("reason").unwrap(), reason.code());
        assert_eq!(marker.get_bool("parked").unwrap(), reason.parked());
        assert_ne!(marker.get_str("id").unwrap(), old.get_str("id").unwrap());
        if !reason.parked() {
            assert!(marker.get_datetime("retry_after").unwrap() > &DateTime::now());
        }
        assert_stale_predecessor_park_is_fenced(store, &predecessor).await;
        assert_eq!(
            store.agent_commands.find_one(filter.clone()).await.unwrap(),
            Some(row)
        );
        assert_eq!(snapshot().await, before);

        match reason {
            Reason::MissingEvidence => {
                store.agent_log.insert_one(saved).await.unwrap();
            }
            Reason::MissingLane => {
                store.agent_command_orders.insert_one(saved).await.unwrap();
            }
            Reason::InvalidEvidence => {
                store
                    .agent_log
                    .replace_one(doc! {"_id": &saved["_id"]}, &saved)
                    .await
                    .unwrap();
            }
            Reason::InvalidFold => {
                let work = saved
                    .get_document("record")
                    .unwrap()
                    .get_document("work")
                    .unwrap();
                store
                    .agent_commands
                    .update_one(
                        filter.clone(),
                        doc! {
                            "$set": {"record.work.observation": &work["observation"]}
                        },
                    )
                    .await
                    .unwrap();
            }
            _ => unreachable!(),
        }
        if reason.parked() {
            f.release_park(id.as_str()).await;
        } else {
            store
                .agent_commands
                .update_one(
                    filter,
                    doc! {
                        "$set": {format!("{FIELD}.retry_after"): DateTime::from_millis(0)}
                    },
                )
                .await
                .unwrap();
        }
        assert!(discovered(store, &pending).await);
        let applied = store.reconcile_command(id).await.unwrap();
        assert_eq!(applied.status, AgentResponseStatus::Failed);
        assert_eq!(
            applied.work.failure.as_ref().unwrap().code,
            CommandFailureCode::RuntimeUnavailable
        );
        assert_eq!(store.get_command(id).await.unwrap(), Some(applied.clone()));
        assert_eq!(store.reconcile_command(id).await.unwrap(), applied);
        assert!(!discovered(store, &pending).await);
        f.cleanup().await;
    }
}

pub(super) async fn assert_corrupt_predecessor_is_parked(
    f: &Fixture,
    pending: &AdmittedAgentCommand,
    original: &Document,
    fields: Document,
) {
    use super::{discovered, seed_predecessor_park};
    use crate::store::agent_commands::reconcile_park::assert_stale_predecessor_park_is_fenced;
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;
    use layer2_core::sandbox::agent_io::{
        AgentCommandStore, AgentCommandWorkerStore, CommandLedgerError,
    };
    let store = &f.store;
    let id = &pending.receipt.envelope.command_id;
    let filter = doc! {"_id": id.as_str()};
    let read = async || {
        store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
    };
    let patch = async |fields| {
        store
            .agent_commands
            .update_one(filter.clone(), doc! {"$set": fields})
            .await
            .unwrap()
    };
    seed_predecessor_park(store, pending, "stop_response_turn_changed").await;
    patch(fields).await;
    let bad = read().await;
    assert_eq!(
        store.get_command(id).await,
        Err(CommandLedgerError::Corrupt)
    );
    assert!(!discovered(store, pending).await);
    let classified = read().await;
    let mut expected = bad.clone();
    expected.insert(FIELD, &classified[FIELD]);
    assert_eq!(classified, expected);
    assert!(!discovered(store, pending).await);
    assert_stale_predecessor_park_is_fenced(store, &bad).await;
    assert_eq!(read().await, classified);
    let marker = classified.get_document(FIELD).unwrap();
    assert_eq!(marker.get_str("reason").unwrap(), "invalid_evidence");
    crate::store::agent_commands::reconcile_park::recovery::assert_park_refuses_release(
        &f.admin,
        &f.admin.database(&f.name),
        id.as_str(),
        marker,
    )
    .await;
    assert_eq!(
        store.reconcile_command(id).await,
        Err(CommandLedgerError::Corrupt)
    );
    patch(doc! {"status": &original["status"], "turn_cancel": &original["turn_cancel"]}).await;
    f.release_park(id.as_str()).await;
    assert!(discovered(store, pending).await);
    assert_eq!(store.reconcile_command(id).await.unwrap(), *pending);
    assert!(!discovered(store, pending).await);
}
