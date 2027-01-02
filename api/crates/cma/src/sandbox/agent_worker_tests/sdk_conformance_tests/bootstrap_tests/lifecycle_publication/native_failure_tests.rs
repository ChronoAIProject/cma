use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
    InMemoryHostedBackend,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{v4::PurgeAgentSlotRequest, RequestFrame, ResponseFrame};
use layer3_adapter::{AdapterError, RuntimeObservation};
use std::collections::HashSet;
use std::sync::{atomic::AtomicBool, OnceLock};

#[derive(Default)]
struct OpenFault {
    next: Mutex<Option<(AgentId, bool)>>,
    requests: Mutex<Vec<(RuntimeHandle, AgentId)>>,
    replace_runtime: Mutex<Option<RuntimeReplacement>>,
    original_claim: Mutex<Option<ActiveOpLease>>,
    publication: Option<Arc<PublicationFault>>,
}

struct RuntimeReplacement {
    agent: AgentId,
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
}

impl OpenFault {
    fn inject(&self, agent: &AgentId, lose_reply: bool) {
        assert!(self
            .next
            .lock()
            .unwrap()
            .replace((agent.clone(), lose_reply))
            .is_none());
    }

    fn sends(&self, agent: &AgentId) -> Vec<RuntimeHandle> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, slot)| slot == agent)
            .map(|(handle, _)| handle.clone())
            .collect()
    }
}

struct FaultBackend(InMemoryHostedBackend, Arc<OpenFault>);

#[async_trait::async_trait]
impl HostedBackend for FaultBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.0.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.0.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.0.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if let HostedMutation::OpenComplete(open) = request {
            let agent = AgentId(open.request.resources.agent_id.as_str().to_owned());
            self.1
                .requests
                .lock()
                .unwrap()
                .push((handle.clone(), agent.clone()));
            let fault = self
                .1
                .next
                .lock()
                .unwrap()
                .take_if(|(target, _)| *target == agent);
            let replacement = self
                .1
                .replace_runtime
                .lock()
                .unwrap()
                .take_if(|replacement| replacement.agent == agent);
            if let Some(replacement) = replacement {
                let row = replacement
                    .database
                    .collection::<Document>("agents")
                    .find_one(doc! {"_id": agent.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    row.get_document("startup_open_payload").unwrap(),
                    &mongodb::bson::serialize_to_document(&open.request).unwrap()
                );
                let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
                    row.get_document("op_lease").unwrap().clone(),
                )
                .unwrap();
                assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
                assert_eq!(lease.op_fence, open.authority_fence);
                assert_eq!(
                    open.request.rt_op_id,
                    lease
                        .effect_keys(agent.as_str())
                        .supervisor_operation_key("open_agent_complete")
                        .as_str()
                );
                *self.1.original_claim.lock().unwrap() = Some(lease);
                intervene(
                    &replacement.store,
                    Intervention {
                        agent: agent.clone(),
                        write: InterveningWrite::Runtime,
                    },
                )
                .await;
            }
            match fault {
                Some((_, true)) => self
                    .0
                    .lose_next_lifecycle_response(handle, &open.request.rt_op_id),
                Some((_, false)) => {
                    return Err(AdapterError::Rejected(
                        "synthetic native Open refusal".into(),
                    ))
                }
                None => {}
            }
        }
        let receipt = self.0.exchange_mutation(handle, request).await?;
        if let (Some(fault), HostedMutation::PurgeSlot(purge)) = (&self.1.publication, request) {
            fault.arm(handle, purge).await;
        }
        Ok(receipt)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.0.teardown(handle).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.0
            .attach_agent(handle, slot, fence, conversation_id, cwd, settings, updates)
            .await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn native_failure_refuses_replacement_before_first_publication() {
    use std::time::Duration;

    let mut results = Vec::new();
    for response_lost in [false, true] {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("a disposable replica set is required");
        let client = Client::with_uri_str(&uri).await.unwrap();
        let trace = Arc::new(OpenFault::default());
        let backend_trace = trace.clone();
        let fixture = ScopedDeleteFixture::with_client(
            client,
            Some(Box::new(move |backend| {
                Arc::new(FaultBackend(backend, backend_trace))
            })),
        )
        .await;
        let h = &fixture.harness;
        let admitted = h.admit("startup-replacement", Vec::new()).await;
        let candidate = fixture.candidate(&admitted.id).await;
        let original_runtime = h
            .store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        trace.inject(&admitted.id, response_lost);
        *trace.replace_runtime.lock().unwrap() = Some(RuntimeReplacement {
            agent: admitted.id.clone(),
            database: fixture.database.clone(),
            store: h.store.clone(),
        });

        let outcome = fixture.try_run(&candidate).await;
        let finished = tokio::time::Instant::now();
        let current = h.stored(&admitted.id).await;
        let row = fixture.row(&admitted.id).await;
        let original_claim = trace.original_claim.lock().unwrap().take().unwrap();
        let retained_claim = fixture.lease(&admitted.id).await;
        let replacement = h
            .store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        let logs = h.store.agent_log(&admitted.id, 0, 100).await.unwrap();
        let sends = trace.sends(&admitted.id);
        eprintln!(
            "replacement evidence: database={} lost_reply={response_lost} outcome={outcome:?} status={:?} runtime_changed={} opens={} original_fence={} retained_fence={} phase={:?} failure_receipt={} preparation_failures={}",
            fixture.database.name(),
            current.status,
            replacement != original_runtime,
            sends.len(),
            original_claim.op_fence,
            retained_claim.op_fence,
            retained_claim.phase,
            row.contains_key("startup_failure_receipt"),
            logs.iter().filter(|entry| entry.kind.initial_preparation_failure().is_some()).count(),
        );

        assert_ne!(replacement, original_runtime);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].as_str(), original_runtime.runtime_id);
        assert_eq!(retained_claim.op_id, original_claim.op_id);
        assert_eq!(retained_claim.op_fence, original_claim.op_fence);
        assert_eq!(
            retained_claim.originating_fence(),
            original_claim.originating_fence()
        );
        assert_eq!(retained_claim.deadline_at_ms, original_claim.deadline_at_ms);
        assert_eq!(retained_claim.owner_member, original_claim.owner_member);
        if !response_lost {
            assert_eq!(retained_claim.phase, OpExecPhase::FencingRollback);
            assert_eq!(retained_claim.lease_until_ms, original_claim.lease_until_ms);
        }
        assert_eq!(current.status, AgentStatus::Starting);
        assert!(current.failure.is_none());
        assert!(row.get_document("startup_failure_receipt").is_err());
        assert!(row.get_document("startup_ready_receipt").is_err());
        let open = row.get_document("startup_open_payload").unwrap();
        assert_eq!(
            open.get_str("rt_op_id").unwrap(),
            original_claim
                .effect_keys(admitted.id.as_str())
                .supervisor_operation_key("open_agent_complete")
                .as_str()
        );
        assert!(!logs
            .iter()
            .any(|item| item.kind.initial_preparation_failure().is_some()));

        let (stop, shutdown) = tokio::sync::watch::channel(false);
        let scheduler = fixture.spawn_startup_sweep(shutdown);
        let previous_claims = row.get_i64("agent_startup_claim_revision").unwrap();
        let mut pickup = None;
        let terminal = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let next = fixture.row(&admitted.id).await;
                if pickup.is_none()
                    && next
                        .get_i64("agent_startup_claim_revision")
                        .is_ok_and(|n| n > previous_claims)
                {
                    pickup = Some(finished.elapsed());
                }
                let writes = next.contains_key("startup_failure_receipt")
                    || next.contains_key("startup_ready_receipt");
                let pending = next
                    .get_document("op_lease")
                    .is_ok_and(|lease| lease.contains_key("op_id"));
                if writes && !pending {
                    break next;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        stop.send_replace(true);
        scheduler.await.unwrap();
        let final_row = fixture.row(&admitted.id).await;
        let _terminal_in_original_window = terminal.ok();
        eprintln!(
            "replacement sweep: database={} lost_reply={response_lost} ready_at={:?} lease_until_ms={} claim_count_before={previous_claims} pickup_ms={:?} claims_after={:?} status={:?} failed={} ready={} opens={}",
            fixture.database.name(),
            row.get_str("work_ready_at").ok(),
            retained_claim.lease_until_ms,
            pickup.map(|time| time.as_millis()),
            final_row.get_i64("agent_startup_claim_revision").ok(),
            final_row.get_str("status"),
            final_row.contains_key("startup_failure_receipt"),
            final_row.contains_key("startup_ready_receipt"),
            trace.sends(&admitted.id).len(),
        );
        let lease = final_row.get_document("op_lease").unwrap();
        let past = mongodb::bson::DateTime::now().timestamp_millis() - 1;
        let agents = fixture.database.collection::<Document>("agents");
        let moved = agents
            .update_one(
                doc! {"_id": admitted.id.as_str(), "op_lease": lease},
                doc! {"$set": {"op_lease.lease_until_ms": past, "op_lease.deadline_at_ms": past}},
            )
            .await
            .unwrap();
        assert_eq!(moved.matched_count, 1);
        let before_expired = fixture.row(&admitted.id).await;
        assert_eq!(before_expired.get("startup_open_provenance"),
            final_row.get("startup_open_provenance"));
        let candidate = fixture.candidate(&admitted.id).await;
        let expired = fixture.try_run(&candidate).await;
        let after_expired = fixture.row(&admitted.id).await;
        let terminal_after_deadline = after_expired.contains_key("startup_failure_receipt");
        eprintln!(
            "replacement after deadline: lost_reply={response_lost} before_claim={:?} after_claim={:?} phase={:?} outcome={:?} status={:?} failed={terminal_after_deadline} ready={} old_pin_retained={}",
            before_expired.get_i64("agent_startup_claim_revision"),
            after_expired.get_i64("agent_startup_claim_revision"),
            after_expired.get_document("op_lease").and_then(|lease| lease.get_str("phase")),
            expired.map_err(|error| error.into_compatibility()),
            after_expired.get_str("status"),
            after_expired.contains_key("startup_ready_receipt"),
            before_expired.get("startup_open_provenance") == after_expired.get("startup_open_provenance"),
        );
        results.push((response_lost, outcome, pickup, terminal_after_deadline, fixture.database));
    }
    for (response_lost, outcome, pickup, terminal, database) in results {
        assert!(pickup.is_some(), "scheduler did not reclaim the original startup (lost reply: {response_lost}); original attempt {outcome:?}");
        assert!(
            terminal,
            "reclaimed startup never reached its terminal receipt after the deadline (lost reply: {response_lost})"
        );
        database.drop().await.unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    KnownAbort,
    TitleAfterAbort,
    CommitAcknowledgement,
    Exhaustion,
}

struct PublicationFault {
    admin: Client,
    app: String,
    fault: Fault,
    database: OnceLock<mongodb::Database>,
    observed: OnceLock<Arc<MongoSandboxStore>>,
    before: OnceLock<Document>,
    title_target: Mutex<Option<AgentId>>,
    armed: AtomicBool,
    commits: AtomicUsize,
    transactions: Mutex<HashSet<(Document, i64)>>,
    sessions: Mutex<Vec<Document>>,
}

impl PublicationFault {
    async fn arm(&self, runtime: &RuntimeHandle, purge: &PurgeAgentSlotRequest) {
        let row = self
            .database
            .get()
            .unwrap()
            .collection::<Document>("agents")
            .find_one(doc! {"_id": purge.request.slot.as_str()})
            .await
            .unwrap()
            .unwrap();
        let lease: ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
        assert_eq!(lease.phase, OpExecPhase::FencingRollback);
        let payload = row.get_document("startup_open_payload").unwrap();
        let reservation = row.get_document("startup_purge_reservation").unwrap();
        assert_eq!(reservation.get("open_action_key"), payload.get("rt_op_id"));
        assert_eq!(reservation.get_str("runtime_id").unwrap(), runtime.as_str());
        assert_eq!(
            reservation.get_str("action_key").unwrap(),
            purge.request.rt_op_id
        );
        assert_eq!(
            reservation.get_i64("authority_fence").unwrap(),
            i64::try_from(purge.authority_fence).unwrap()
        );
        self.before.set(row).unwrap();
        let (mode, mut data) = match self.fault {
            Fault::CommitAcknowledgement => (
                doc! {"times": 5_i32}.into(),
                doc! {
                    "failCommands": ["commitTransaction"],
                    "writeConcernError": {
                        "code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "injected lost commit acknowledgement",
                    },
                },
            ),
            fault => {
                let mode = if matches!(fault, Fault::Exhaustion) {
                    "alwaysOn".into()
                } else {
                    doc! {"times": 1_i32}.into()
                };
                (
                    mode,
                    doc! {
                        "failCommands": ["update"], "errorCode": 112_i32,
                        "errorLabels": ["TransientTransactionError"],
                    },
                )
            }
        };
        data.insert("appName", &self.app);
        set_failpoint(&self.admin, mode, data).await;
        self.armed.store(true, Ordering::SeqCst);
    }

    fn observe(&self, event: CommandEvent) {
        if !self.armed.load(Ordering::SeqCst) {
            return;
        }
        match &event {
            CommandEvent::Started(event) if event.command.contains_key("autocommit") => {
                let session = event.command.get_document("lsid").ok().map(|session| {
                    let mut sessions = self.sessions.lock().unwrap();
                    match sessions.iter().position(|seen| seen == session) {
                        Some(index) => index,
                        None => {
                            sessions.push(session.clone());
                            sessions.len() - 1
                        }
                    }
                });
                eprintln!(
                    "failure command: fault={:?} request={} session={session:?} transaction={:?} first={:?} command={} collection={:?} lineage={}",
                    self.fault,
                    event.request_id,
                    event.command.get_i64("txnNumber").ok(),
                    event.command.get_bool("startTransaction").ok(),
                    event.command_name,
                    event.command.get_str(&event.command_name).ok(),
                    event.command.get_str("comment").ok() == Some("agent.startup_lineage"),
                );
            }
            CommandEvent::Succeeded(event) if event.command_name == "commitTransaction" => {
                let write_concern_error = event
                    .reply
                    .get_document("writeConcernError")
                    .ok()
                    .and_then(|error| error.get_i32("code").ok());
                eprintln!(
                    "failure commit reply: request={} write_concern_error={write_concern_error:?}",
                    event.request_id
                );
            }
            CommandEvent::Failed(event) => {
                eprintln!(
                    "failure command error: request={} command={} transient={} unknown_commit={}",
                    event.request_id,
                    event.command_name,
                    event
                        .failure
                        .contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR),
                    event
                        .failure
                        .contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT),
                );
            }
            _ => {}
        }
        match event {
            CommandEvent::Started(event) => {
                let command = &event.command;
                let (Ok(session), Ok(number), Ok(false)) = (
                    command.get_document("lsid"),
                    command.get_i64("txnNumber"),
                    command.get_bool("autocommit"),
                ) else {
                    return;
                };
                let transaction = (session.clone(), number);
                let mut transactions = self.transactions.lock().unwrap();
                // The publication reads the exact stored cause before its first
                // write. Purge reservation and its readback ask only for existence.
                if event.db == self.database.get().unwrap().name()
                    && command.get_str("find").ok() == Some("agents")
                    && command.get_document("filter").is_ok_and(|filter| {
                        filter.get_str("op_lease.op_kind").ok() == Some("start_agent")
                            && filter.get_str("op_lease.phase").ok() == Some("fencing_rollback")
                            && filter.get_str("op_rollback_cause").ok() == Some("effect_refused")
                    })
                {
                    transactions.insert(transaction);
                } else if event.command_name == "commitTransaction"
                    && transactions.contains(&transaction)
                {
                    self.commits.fetch_add(1, Ordering::SeqCst);
                }
            }
            CommandEvent::Failed(event)
                if event.command_name == "update"
                    && event
                        .failure
                        .contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR) =>
            {
                let target = self.title_target.lock().unwrap().take();
                if let Some(agent) = target {
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current().block_on(intervene(
                            self.observed.get().unwrap(),
                            Intervention {
                                agent,
                                write: InterveningWrite::Title,
                            },
                        ));
                    });
                }
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn failure_publication_uses_one_native_result_after_abort_or_unknown_ack() {
    for fault in [
        Fault::KnownAbort,
        Fault::TitleAfterAbort,
        Fault::CommitAcknowledgement,
        Fault::Exhaustion,
    ] {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("a disposable replica set is required");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let publication = Arc::new(PublicationFault {
            admin: admin.clone(),
            app: format!("cma-startup-failure-{}", uuid::Uuid::new_v4().simple()),
            fault,
            database: OnceLock::new(),
            observed: OnceLock::new(),
            before: OnceLock::new(),
            title_target: Mutex::new(None),
            armed: AtomicBool::new(false),
            commits: AtomicUsize::new(0),
            transactions: Mutex::new(HashSet::new()),
            sessions: Mutex::new(Vec::new()),
        });
        let callback = publication.clone();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(publication.app.clone());
        options.command_event_handler =
            Some(EventHandler::callback(move |event| callback.observe(event)));
        let client = Client::with_options(options).unwrap();
        let trace = Arc::new(OpenFault {
            publication: Some(publication.clone()),
            ..OpenFault::default()
        });
        let backend_trace = trace.clone();
        let fixture = ScopedDeleteFixture::with_client(
            client,
            Some(Box::new(move |backend| {
                Arc::new(FaultBackend(backend, backend_trace))
            })),
        )
        .await;
        assert!(publication.database.set(fixture.database.clone()).is_ok());
        if matches!(fault, Fault::TitleAfterAbort) {
            let view = MongoSandboxStore::open(&admin, fixture.database.name())
                .await
                .unwrap();
            assert!(publication.observed.set(Arc::new(view)).is_ok());
        }
        let h = &fixture.harness;
        let admitted = h.admit("startup-rollback-failpoint", Vec::new()).await;
        let candidate = fixture.candidate(&admitted.id).await;
        trace.inject(&admitted.id, false);
        if matches!(fault, Fault::TitleAfterAbort) {
            *publication.title_target.lock().unwrap() = Some(admitted.id.clone());
        }
        let outcome = fixture.try_run(&candidate).await;
        set_failpoint(&admin, "off".into(), doc! {}).await;
        let agent = h.stored(&admitted.id).await;
        let row = fixture.row(&admitted.id).await;
        let logs = h.store.agent_log(&admitted.id, 0, 100).await.unwrap();
        let before = publication
            .before
            .get()
            .expect("Open and Purge custody must commit before the result fault");
        let failures = logs
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Starting,
                        to: AgentStatus::Failed,
                    }
                )
            })
            .count();
        assert_eq!(
            trace.sends(&admitted.id).as_slice(),
            std::slice::from_ref(&h.runtime)
        );
        let bodies = publication.transactions.lock().unwrap().len();
        let commits = publication.commits.load(Ordering::SeqCst);
        eprintln!(
            "failure result evidence: database={} fault={fault:?} outcome={outcome:?} status={:?} observed_bodies={bodies} observed_commits={commits} failed_logs={failures} failure_receipt={} lease_operation={}",
            fixture.database.name(),
            agent.status,
            row.contains_key("startup_failure_receipt"),
            row.get_document("op_lease").is_ok_and(|lease| lease.contains_key("op_id")),
        );
        match fault {
            Fault::KnownAbort | Fault::CommitAcknowledgement => {
                assert!(matches!(outcome, Ok(ScheduleOutcome::Completed)));
                assert_eq!(agent.status, AgentStatus::Failed);
                assert_eq!(
                    agent.failure.as_ref().unwrap().class,
                    "agent_startup_refused"
                );
                assert_eq!(failures, 1);
                let witness = row.get_document("startup_failure_receipt").unwrap();
                assert_eq!(
                    witness.get("reservation"),
                    before.get("startup_purge_reservation")
                );
                if matches!(fault, Fault::KnownAbort) {
                    assert_eq!(bodies, 2, "KnownAbort failure publication bodies");
                } else {
                    assert!(commits >= 5);
                }
            }
            Fault::TitleAfterAbort | Fault::Exhaustion => {
                assert_eq!(agent.status, AgentStatus::Starting);
                assert!(agent.failure.is_none());
                assert_eq!(failures, 0);
                assert_eq!(
                    row.get("startup_open_payload"),
                    before.get("startup_open_payload")
                );
                assert_eq!(
                    row.get("startup_purge_reservation"),
                    before.get("startup_purge_reservation")
                );
                assert!(row.get_document("startup_failure_receipt").is_err());
                if matches!(fault, Fault::TitleAfterAbort) {
                    assert!(matches!(outcome, Ok(ScheduleOutcome::Idle)));
                    assert_eq!(
                        agent.title.as_deref(),
                        Some("Title saved during the aborted publication")
                    );
                } else {
                    assert!(matches!(
                        outcome.map_err(|error| error.into_compatibility()),
                        Err(SandboxStoreError::Conflict)
                    ));
                    assert_eq!(bodies, 5);
                }
            }
        }
        fixture.database.drop().await.unwrap();
    }
}
