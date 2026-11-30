use super::*;
use crate::store::member_write_diagnostics::driver_code;
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client};
use std::collections::HashMap;
use std::sync::Mutex;
use tracing::instrument::WithSubscriber;

struct Fixture {
    admin: Database,
    db: Database,
    writer: MongoNativePoolAdmission,
    app: String,
    inserts: Arc<Mutex<Vec<String>>>,
    fence_trace: Arc<Mutex<FenceTrace>>,
    before_fence: Arc<Mutex<Option<FenceInterference>>>,
}

#[derive(Default)]
struct FenceTrace {
    commands: Vec<ObservedCommand>,
    requests: HashMap<i32, usize>,
}

struct ObservedCommand {
    name: String,
    session: Document,
    transaction: i64,
    result: Option<Result<(), Option<i32>>>,
}

struct FenceInterference {
    rows: mongodb::Collection<Document>,
    sandbox: String,
    update: Document,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let app = format!("cma_native_pool_retry_{}", uuid::Uuid::new_v4().simple());
        let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        crate::store::transaction_barrier::bind(&mut options, &app);
        let inserts = Arc::new(Mutex::new(Vec::new()));
        let captured = inserts.clone();
        let fence_trace = Arc::new(Mutex::new(FenceTrace::default()));
        let trace = fence_trace.clone();
        let before_fence = Arc::new(Mutex::<Option<FenceInterference>>::new(None));
        let interfere = before_fence.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| match event {
            CommandEvent::Started(event) => {
                if matches!(event.command.get_str("insert"), Ok(name) if name == SETTINGS) {
                    for row in event.command.get_array("documents").unwrap() {
                        let id = row.as_document().unwrap().get_str("_id").unwrap();
                        captured.lock().unwrap().push(id.to_owned());
                    }
                }
                let fence = matches!(event.command.get_str("update"), Ok("sandboxes"))
                    && matches!(event.command.get_bool("autocommit"), Ok(false));
                if fence || event.command_name == "abortTransaction" {
                    let mut trace = trace.lock().unwrap();
                    let index = trace.commands.len();
                    trace.requests.insert(event.request_id, index);
                    trace.commands.push(ObservedCommand {
                        name: event.command_name,
                        session: event.command.get_document("lsid").unwrap().clone(),
                        transaction: event.command.get_i64("txnNumber").unwrap(),
                        result: None,
                    });
                }
                if fence {
                    let change = interfere.lock().unwrap().take();
                    if let Some(change) = change {
                        tokio::task::block_in_place(|| {
                            tokio::runtime::Handle::current().block_on(async {
                                let result = change
                                    .rows
                                    .update_one(doc! {"_id": change.sandbox}, change.update)
                                    .await
                                    .unwrap();
                                assert_eq!(result.modified_count, 1);
                            });
                        });
                    }
                }
            }
            CommandEvent::Succeeded(event) => {
                trace.lock().unwrap().record(event.request_id, Ok(()))
            }
            CommandEvent::Failed(event) => trace
                .lock()
                .unwrap()
                .record(event.request_id, Err(driver_code(&event.failure))),
            _ => {}
        }));
        let db = Client::with_options(options).unwrap().database(&app);
        let writer = MongoNativePoolAdmission::open(&db, "fixture", "ns", "deployment").unwrap();
        Self {
            admin,
            db,
            writer,
            app,
            inserts,
            fence_trace,
            before_fence,
        }
    }

    async fn fail(&self, commands: &[&str], count: i32, code: i32, label: &str) {
        self.fail_command(
            commands,
            count,
            doc! {"errorCode": code, "errorLabels": [label]},
        )
        .await;
    }

    async fn fail_command(&self, commands: &[&str], count: i32, mut action: Document) {
        self.inserts.lock().unwrap().clear();
        self.fence_trace.lock().unwrap().commands.clear();
        self.fence_trace.lock().unwrap().requests.clear();
        action.insert("appName", &self.app);
        action.insert("failCommands", commands.to_vec());
        self.admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": count},
                "data": action
            })
            .await
            .unwrap();
    }

    async fn disable(&self) -> Vec<String> {
        self.admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        self.inserts.lock().unwrap().clone()
    }

    async fn assert_gate(&self, config_sha256: &str, active: i64) {
        let gate = self.writer.gate(config_sha256).unwrap();
        let row = self.writer.rows.find_one(doc! {"_id": gate}).await.unwrap();
        assert_eq!(row.map_or(0, |row| row.get_i64("active").unwrap()), active);
        assert_eq!(
            self.writer
                .rows
                .count_documents(doc! {"kind": KIND, "state": "dispatched"})
                .await
                .unwrap(),
            active as u64
        );
    }

    fn interfere_at_fence(&self, claimed: &Sandbox, update: Document) {
        *self.before_fence.lock().unwrap() = Some(FenceInterference {
            rows: self
                .admin
                .client()
                .database(self.db.name())
                .collection("sandboxes"),
            sandbox: claimed.id.to_string(),
            update,
        });
    }

    async fn reserve_under_claim(
        &self,
        store: &crate::store::MongoSandboxStore,
        claimed: &Sandbox,
        allocation: &NativePoolAllocation<'_>,
    ) -> layer3_adapter::Result<String> {
        let authority = WorkAuthority::new(
            ClaimedWork::Sandbox(Box::new(claimed.clone())),
            tokio::time::Instant::now(),
        );
        crate::store::work_publication::scope(
            store,
            authority.run(
                async { Ok(self.writer.reserve(allocation).await) },
                || async {
                    store
                        .renew_sandbox_authority(
                            claimed,
                            &layer2_core::now_rfc3339(),
                            &work_lease_deadline(),
                        )
                        .await
                },
            ),
        )
        .await
        .unwrap()
    }
}

impl FenceTrace {
    fn record(&mut self, request: i32, result: Result<(), Option<i32>>) {
        if let Some(index) = self.requests.remove(&request) {
            self.commands[index].result = Some(result);
        }
    }

    fn failed_fences_and_first_aborts(&self) -> Vec<(&ObservedCommand, &ObservedCommand)> {
        self.commands
            .iter()
            .enumerate()
            .filter_map(|(index, fence)| {
                if fence.name != "update" || fence.result != Some(Err(Some(112))) {
                    return None;
                }
                let abort = self.commands[index + 1..]
                    .iter()
                    .find(|row| {
                        row.name == "abortTransaction"
                            && row.session == fence.session
                            && row.transaction == fence.transaction
                    })
                    .expect("failed fence must issue an abort on the same transaction");
                Some((fence, abort))
            })
            .collect()
    }
}

#[derive(Clone, Default)]
struct LogOutput(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with failpoints"]
async fn native_pool_allocation_logs_sanitized_snapshot_and_fence_failures() {
    let fixture = Fixture::new().await;
    let store = crate::store::MongoSandboxStore::open(fixture.db.client(), fixture.db.name())
        .await
        .unwrap()
        .with_renewable_work(true);
    let claimed = claim_provisioning(&store).await;
    let binding = binding();
    let allocation = NativePoolAllocation {
        sandbox_id: claimed.id.as_str(),
        ..allocation(&binding)
    };
    let output = LogOutput::default();
    let captured = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || captured.clone())
        .finish();

    async {
        fixture
            .fail(&["aggregate"], 1, 50, "TransientTransactionError")
            .await;
        let snapshot = fixture.writer.reserve(&allocation).await;
        assert!(fixture.disable().await.is_empty());
        assert!(matches!(snapshot, Err(AdapterError::Unavailable(_))));

        let authority = WorkAuthority::new(
            ClaimedWork::Sandbox(Box::new(claimed.clone())),
            tokio::time::Instant::now(),
        );
        crate::store::work_publication::scope(
            &store,
            authority.run(
                async {
                    fixture
                        .fail(
                            &["update", "abortTransaction"],
                            2,
                            112,
                            "TransientTransactionError",
                        )
                        .await;
                    let fence = fixture.writer.reserve(&allocation).await;
                    assert!(fixture.disable().await.is_empty());
                    assert!(matches!(fence, Err(AdapterError::Unavailable(_))));
                    Ok::<_, SandboxStoreError>(())
                },
                || async {
                    store
                        .renew_sandbox_authority(
                            &claimed,
                            &layer2_core::now_rfc3339(),
                            &work_lease_deadline(),
                        )
                        .await
                },
            ),
        )
        .await
        .unwrap();
    }
    .with_subscriber(subscriber)
    .await;

    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let warnings = logs
        .lines()
        .filter(|line| line.contains("Native pool allocation reservation failed"))
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 2, "{logs}");
    for (line, phase, code) in [
        (warnings[0], "snapshot_barrier", 50),
        (warnings[1], "work_fence", 112),
    ] {
        assert!(line.contains(&format!("phase=\"{phase}\"")), "{line}");
        assert!(line.contains(&format!("driver_code={code}")), "{line}");
        assert!(line.contains("retry=false"), "{line}");
    }
    assert!(!logs.contains("failCommand failpoint"), "{logs}");
    assert!(!logs.contains(fixture.db.name()), "{logs}");
    fixture.assert_gate(allocation.config_sha256, 0).await;
    fixture.db.drop().await.unwrap();
}

#[derive(Clone, Copy, Debug)]
enum WorkFenceCase {
    CleanAbort,
    AlreadyAborted,
    LostAbortReply,
    RevokedClaim,
    Exhausted,
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires disposable MongoDB replica set with failpoints"]
async fn native_pool_allocation_replays_only_a_confirmed_work_fence_abort() {
    use WorkFenceCase::*;
    for case in [
        CleanAbort,
        AlreadyAborted,
        LostAbortReply,
        RevokedClaim,
        Exhausted,
    ] {
        let fixture = Fixture::new().await;
        let store = crate::store::MongoSandboxStore::open(fixture.db.client(), fixture.db.name())
            .await
            .unwrap()
            .with_renewable_work(true);
        let claimed = claim_provisioning(&store).await;
        let binding = binding();
        let allocation = NativePoolAllocation {
            sandbox_id: claimed.id.as_str(),
            ..allocation(&binding)
        };
        match case {
            CleanAbort | RevokedClaim | Exhausted => {
                let count = if matches!(case, Exhausted) { 3 } else { 1 };
                fixture
                    .fail(&["update"], count, 112, "TransientTransactionError")
                    .await;
                if matches!(case, RevokedClaim) {
                    fixture.interfere_at_fence(
                        &claimed,
                        doc! {"$set":{"record.work.lease.holder":"superseded"}},
                    );
                }
            }
            AlreadyAborted | LostAbortReply => {
                if matches!(case, LostAbortReply) {
                    fixture
                        .fail_command(&["abortTransaction"], 1, doc! {"closeConnection":true})
                        .await;
                }
                fixture
                    .interfere_at_fence(&claimed, doc! {"$inc":{"work_publication_fence":1_i64}});
            }
        }

        let result = fixture
            .reserve_under_claim(&store, &claimed, &allocation)
            .await;
        let inserts = fixture.disable().await;
        {
            let trace = fixture.fence_trace.lock().unwrap();
            let failures = trace.failed_fences_and_first_aborts();
            let abort_result = match case {
                AlreadyAborted => Err(Some(251)),
                LostAbortReply => Err(None),
                _ => Ok(()),
            };
            assert_eq!(
                failures.len(),
                if matches!(case, Exhausted) { 3 } else { 1 },
                "{case:?}"
            );
            for (_, abort) in &failures {
                assert_eq!(abort.result, Some(abort_result), "{case:?}");
            }
            let fences: Vec<_> = trace
                .commands
                .iter()
                .filter(|row| row.name == "update")
                .collect();
            let starts = match case {
                LostAbortReply => 1,
                Exhausted => 3,
                _ => 2,
            };
            assert_eq!(fences.len(), starts, "{case:?}");
            for pair in fences.windows(2) {
                assert_ne!(
                    (&pair[0].session, pair[0].transaction),
                    (&pair[1].session, pair[1].transaction),
                    "{case:?}"
                );
            }
        }
        if matches!(case, CleanAbort | AlreadyAborted) {
            let permit = result.unwrap();
            assert_eq!(inserts, [permit]);
            fixture.assert_gate(allocation.config_sha256, 1).await;
        } else {
            assert!(
                matches!(result, Err(AdapterError::Unavailable(_))),
                "{case:?}"
            );
            assert!(inserts.is_empty(), "{case:?}");
            fixture.assert_gate(allocation.config_sha256, 0).await;
        }
        fixture.db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with failpoints"]
async fn native_pool_allocation_retry_requires_a_confirmed_write_conflict() {
    let fixture = Fixture::new().await;
    let binding = binding();
    let allocation = allocation(&binding);
    let config = allocation.config_sha256;

    for command in ["insert", "commitTransaction"] {
        fixture
            .fail(&[command], 1, 112, "TransientTransactionError")
            .await;
        let result = fixture.writer.reserve(&allocation).await;
        let inserts = fixture.disable().await;
        let permit = result.unwrap();
        assert_eq!(inserts, [permit.clone(), permit.clone()]);
        fixture.assert_gate(config, 1).await;
        fixture.writer.release(&permit).await.unwrap();
    }

    fixture
        .fail(&["insert"], 10, 112, "TransientTransactionError")
        .await;
    let exhausted = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(exhausted, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 3);
    assert!(inserts.iter().all(|permit| permit == &inserts[0]));
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(
            &["insert", "abortTransaction"],
            2,
            112,
            "TransientTransactionError",
        )
        .await;
    let abort_unknown = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(abort_unknown, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(
            &["commitTransaction"],
            20,
            50,
            "UnknownTransactionCommitResult",
        )
        .await;
    let ambiguous = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(ambiguous, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(&["insert"], 1, 112, "TransientTransactionError")
        .await;
    let target = fixture.writer.reserve_target(config).await;
    let inserts = fixture.disable().await;
    assert!(matches!(target, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    assert!(fixture.writer.close_for_retirement(&binding).await.unwrap());
    let held = fixture.writer.reserve(&allocation).await;
    assert!(matches!(held, Err(AdapterError::Unavailable(reason))
        if reason == "native pool admission is held or changed concurrently"));
    fixture.assert_gate(config, 0).await;
    fixture.db.drop().await.unwrap();
}
