use super::super::connection_contention_tests::with_heartbeat;
use super::super::first_message_contention_tests::scoped_startup::Fixture;
use super::*;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use mongodb::Client;

#[derive(Clone, Copy, Debug)]
enum PublicationFault {
    Transient,
    Exhausted,
    UnknownCommit,
    OwnerMetadata,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn committed_open_hands_off_one_command_through_publication_failures() {
    for fault in [
        PublicationFault::Transient,
        PublicationFault::Exhausted,
        PublicationFault::UnknownCommit,
        PublicationFault::OwnerMetadata,
    ] {
        crate::store::transaction_terminal::box_future(|| verify_publication_handoff(fault)).await;
    }
}

async fn verify_publication_handoff(fault: PublicationFault) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("disposable failpoint-enabled replica set");
    let app = format!("cma-startup-handoff-{}", uuid::Uuid::new_v4().simple());
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let ready_writes = Arc::new(Mutex::new(Vec::new()));
    let commits = Arc::new(Mutex::new(Vec::new()));
    if matches!(fault, PublicationFault::UnknownCommit) {
        let ready_writes = Arc::clone(&ready_writes);
        let commits = Arc::clone(&commits);
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            let (Ok(session), Ok(number)) = (
                event.command.get_document("lsid"),
                event.command.get_i64("txnNumber"),
            ) else {
                return;
            };
            if event.command_name == "commitTransaction" {
                commits.lock().unwrap().push((session.clone(), number));
            } else if event.command.get_array("updates").is_ok_and(|updates| {
                updates.iter().any(|update| {
                    update.as_document().is_some_and(|update| {
                        update.get_document("u").is_ok_and(|update| {
                            update
                                .get_document("$set")
                                .is_ok_and(|fields| fields.contains_key("startup_ready_receipt"))
                        })
                    })
                })
            }) {
                ready_writes.lock().unwrap().push((session.clone(), number));
            }
        }));
    }
    let mut fixture = Fixture::new(Client::with_options(options).unwrap()).await;
    let harness = &fixture.harness;
    let agent = harness
        .admit_with_first_message("startup-handoff", Vec::new(), Some("Run once"))
        .await;
    let original_command = fixture.command(&agent).await.unwrap();
    let admitted = fixture.admitted_lease(&agent.id).await;
    assert_eq!(admitted.op_kind, MajorOpKind::StartAgent);
    let key = admitted
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
    let attempt = tokio::time::timeout(Duration::from_secs(10), async {
        let work = fixture.try_run_startup_if_due(&agent.id);
        tokio::pin!(work);
        tokio::select! {
            settled = settled => settled.expect("the receiver committed Open"),
            result = &mut work => panic!("startup finished before the Open reply: {result:?}"),
        }
        let claimed = fixture.admitted_lease(&agent.id).await;
        assert_eq!(claimed.op_id, admitted.op_id);
        assert_eq!(claimed.originating_fence(), admitted.originating_fence());
        assert!(claimed.lease_until_ms <= claimed.deadline_at_ms);
        assert!(fixture.wake.is_empty());
        assert_eq!(fixture.command(&agent).await.unwrap(), original_command);
        match fault {
            PublicationFault::OwnerMetadata => {
                let mut current = harness.stored(&agent.id).await;
                let revision = current.revision;
                current.conversation.preferences.title = Some("Renamed".into());
                current.conversation.preferences.revision += 1;
                current.revision += 1;
                harness.store.save_agent(revision, current).await.unwrap();
            }
            PublicationFault::Transient | PublicationFault::Exhausted => {
                let count = match fault {
                    PublicationFault::Transient => 1_i32,
                    _ => 64_i32,
                };
                admin
                    .run_command(doc! {
                        "configureFailPoint": "failCommand", "mode": {"times": count},
                        "data": {"failCommands": ["update"], "appName": &app,
                            "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"]},
                    })
                    .await
                    .unwrap();
            }
            PublicationFault::UnknownCommit => {
                admin
                    .run_command(doc! {
                        "configureFailPoint": "failCommand", "mode": {"times": 10_i32},
                        "data": {"failCommands": ["commitTransaction"], "appName": &app,
                            "writeConcernError": {"code": 50_i32,
                                "codeName": "MaxTimeMSExpired",
                                "errmsg": "injected startup acknowledgement loss"}},
                    })
                    .await
                    .unwrap();
            }
        }
        release.send(()).unwrap();
        work.await
    })
    .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let attempt = attempt.expect("bounded startup attempt");
    let retry_bound = if matches!(fault, PublicationFault::Exhausted) {
        assert!(matches!(
            attempt.expect_err("publication retries must be exhausted").into_compatibility(),
            SandboxStoreError::Unavailable(reason)
                if reason == crate::store::agent_worker_transaction::startup_transaction::WRITE_CONFLICT
        ));
        assert!(fixture.wake.is_empty());
        let pending = harness.stored(&agent.id).await;
        assert_eq!(pending.status, AgentStatus::Starting);
        assert!(pending.conversation.conversation_id.is_none());
        assert_eq!(fixture.command(&agent).await.unwrap(), original_command);
        let remaining = fixture.admitted_lease(&agent.id).await;
        assert_eq!(remaining.op_id, admitted.op_id);
        assert_eq!(remaining.originating_fence(), admitted.originating_fence());
        assert!(remaining.lease_until_ms <= remaining.deadline_at_ms);
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let live_millis =
            u64::try_from(remaining.lease_until_ms.saturating_sub(now)).unwrap_or_default();
        let live_for = Duration::from_millis(live_millis);
        assert!(live_for <= ActiveOpLease::LEASE_DURATION);
        live_for + ActiveOpLease::LEASE_DURATION
    } else {
        Duration::from_secs(20)
    };
    let ready = tokio::time::timeout(
        retry_bound,
        with_heartbeat(&fixture.coordinator, async {
            loop {
                let current = harness.stored(&agent.id).await;
                if current.status == AgentStatus::Ready {
                    return current;
                }
                fixture.run_startup_if_due(&agent.id).await;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }),
    )
    .await
    .expect("original Open reaches Ready");
    if matches!(fault, PublicationFault::OwnerMetadata) {
        assert_eq!(
            ready.conversation.preferences.title.as_deref(),
            Some("Renamed")
        );
    }
    if matches!(fault, PublicationFault::UnknownCommit) {
        let ready_writes = ready_writes.lock().unwrap();
        let [transaction] = ready_writes.as_slice() else {
            panic!("ambiguous acknowledgement must not repeat Ready");
        };
        let commits = commits.lock().unwrap();
        assert!(
            commits
                .iter()
                .filter(|commit| *commit == transaction)
                .count()
                > 1
        );
    }
    assert!(ready.operation_lease().is_none());
    let row = fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! {"_id": ready.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let receipt = row
        .get_document("startup_ready_receipt")
        .unwrap()
        .get_document("proof")
        .unwrap();
    assert_eq!(receipt.get_str("effect_key").unwrap(), key.as_str());
    let command = fixture.command(&agent).await.unwrap();
    assert_eq!(command.get("_id"), original_command.get("_id"));
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert!(harness.backend.prompt_acceptances().is_empty());
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    assert!(fixture.wake.is_empty());
    let command_id = AgentCommandId(command.get_str("_id").unwrap().into());
    let authority = fixture.authority(&ready).await;
    let worker = super::super::sdk_conformance_tests::command_worker_for_startup(
        harness,
        "startup-handoff-command",
    )
    .await;
    authority
        .run(crate::store::transaction_terminal::box_future(|| {
            worker.run_scheduled(&command_id)
        }))
        .await
        .unwrap()
        .unwrap();
    let dispatched = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert!(dispatched.work.lease.is_none());
    assert!(dispatched.work.dispatch.is_some());
    assert_eq!(harness.backend.prompt_acceptances().len(), 1);
    fixture.database.drop().await.unwrap();
}
