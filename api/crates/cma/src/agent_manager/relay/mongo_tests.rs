use super::*;
use layer2_core::agent_ownership::{observed_transport, transport_observation_scope};
use layer3_adapter::{
    hosted::{HostedAgentOpenSettings, HostedControlTransport},
    owner_control::{OwnerControlRoute, OwnerControlRouter},
    wire::{AgentOpenReceipt, FencedReceipt, FencedRequest, RequestFrame, ResponseFrame},
    AgentLaunch, BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest,
    BrowserState, ConversationChannel, ConversationUpdate, RuntimeHandle,
};
use std::sync::Mutex;

#[path = "settings_http_tests.rs"]
mod settings;

#[path = "drain_tests.rs"]
mod drain;

#[path = "tests/file_handoff.rs"]
mod file_handoff;

#[path = "shared_stream_tests.rs"]
mod shared_streams;

#[path = "preferences_tests.rs"]
mod preferences;

struct BrowserStatusTransport(Mutex<Vec<OwnershipToken>>);
#[async_trait::async_trait]
impl HostedControlTransport for BrowserStatusTransport {
    async fn exchange(
        &self,
        _: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        let RequestFrame::Browser(request) = request else {
            panic!("unexpected control")
        };
        assert_eq!(request.operation, BrowserOperation::Status);
        self.0.lock().unwrap().push(
            layer2_core::agent_ownership::execution_owner()
                .expect("browser status has current owner authority"),
        );
        Ok(ResponseFrame::Browser(BrowserReceipt {
            agent_id: request.agent_id,
            boot_id: request.boot_id,
            observation: BrowserObservation::idle(BrowserState::Ready),
        }))
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: FencedRequest<AgentLaunch>,
        _: Option<String>,
        _: HostedAgentOpenSettings,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        unreachable!()
    }
    async fn retire(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        unreachable!()
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn maintenance_control_uses_owner_and_captures_epoch_with_real_mongo_lineage() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
    for count in [2, 3] {
        let (mongo, name, durable) = database().await;
        let (sandbox, agent) = fixture(&durable, "maintenance-relay").await;
        let durable = Arc::new(durable);
        let (store, instances) = cluster(count).await;
        store.set_parent(agent.id.clone(), sandbox.id.clone());
        let (owner, authority) = acquire(&store, &instances, &agent.id).await;
        let mut transports = Vec::new();
        for instance in &instances {
            let transport = Arc::new(BrowserStatusTransport(Mutex::default()));
            instance.relay.install_controls(
                durable.clone(),
                vec![(OwnerControlRoute::new("synthetic"), transport.clone())],
            );
            transports.push(transport);
        }
        let runtime = RuntimeHandle(sandbox.runtime.unwrap().runtime_id);
        let frame = BrowserRequest {
            agent_id: layer3_adapter::AgentSlot::new(agent.id.to_string()),
            sandbox_id: sandbox.id.to_string(),
            runtime_generation: 1,
            boot_id: "synthetic-boot".into(),
            operation: BrowserOperation::Status,
            observer: None,
            context_id: None,
        };
        let request = RequestFrame::Browser(frame.clone());
        for instance in &instances {
            transport_observation_scope(async {
                let result = instance
                    .relay
                    .route("synthetic", &runtime, &request)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    result,
                    ResponseFrame::Browser(BrowserReceipt {
                        agent_id: frame.agent_id.clone(),
                        boot_id: frame.boot_id.clone(),
                        observation: BrowserObservation::idle(BrowserState::Ready),
                    })
                );
                assert_eq!(observed_transport(&agent.id), Some(authority.token.clone()));
            })
            .await;
        }
        for (index, transport) in transports.iter().enumerate() {
            assert_eq!(
                transport.0.lock().unwrap().len(),
                if index == owner { count } else { 0 }
            );
        }
        assert!(instances[(owner + 1) % count]
            .relay
            .route(
                "synthetic",
                &RuntimeHandle("wrong-runtime".into()),
                &request
            )
            .await
            .unwrap()
            .is_err());
        // Only never-adopted prepared Agents may use legacy control. A released
        // permanent epoch must still refuse fallback if its aggregate is absent.
        let unadopted = RequestFrame::Browser(BrowserRequest {
            agent_id: layer3_adapter::AgentSlot::new("prepared-unadopted"),
            ..frame
        });
        assert!(instances[0]
            .relay
            .route("synthetic", &runtime, &unadopted)
            .await
            .is_none());
        mongo
            .database(&name)
            .collection::<mongodb::bson::Document>("agents")
            .delete_one(mongodb::bson::doc! {"_id": agent.id.as_str()})
            .await
            .unwrap();
        instances[owner]
            .coordinator
            .handoff(&authority, async { Ok(()) })
            .await
            .unwrap();
        assert!(store.owner(&agent.id).await.unwrap().is_none());
        assert!(instances[0]
            .relay
            .route("synthetic", &runtime, &request)
            .await
            .unwrap()
            .is_err());
        mongo.database(&name).drop().await.unwrap();
    }
}

#[path = "tests/file_read_retry/mod.rs"]
mod file_read_retry;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn local_commit_wakes_before_next_tick() {
    use futures_util::FutureExt as _;
    use mongodb::bson::{doc, Document};
    use mongodb::options::WriteConcern;
    let (mongo, name, _) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let receipts = mongo
        .database(&name)
        .collection::<Document>("poke_receipts");
    let (_, instances) = cluster(1).await;
    let (wake, lanes) = poke::tests::configure(&instances[0]).await;
    let sandbox = layer2_core::SandboxId("sbx-poke-commit".into());
    let mut session = mongo.start_session().await.unwrap();
    session
        .start_transaction()
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    receipts
        .insert_one(doc! {"_id": "operation", "phase": "in_flight"})
        .session(&mut session)
        .await
        .unwrap();
    assert!(lanes[0].notified().now_or_never().is_none());
    session.commit_transaction().await.unwrap();
    wake.committed(&sandbox, WorkKind::Sandbox);
    assert!(lanes[0].notified().now_or_never().is_some());
    assert!(lanes[1..]
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    let receipt = receipts
        .find_one(doc! {"_id": "operation"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.get_str("phase").unwrap(), "in_flight");
    wake.in_flight(&sandbox, WorkKind::Sandbox);
    assert!(lanes[0].notified().now_or_never().is_some());
    receipts
        .update_one(
            doc! {"_id": "operation"},
            doc! {"$set": {"phase": "terminal"}},
        )
        .await
        .unwrap();
    let receipt = receipts
        .find_one(doc! {"_id": "operation"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.get_str("phase").unwrap(), "terminal");
    assert!(lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    mongo.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn uncommitted_write_never_wakes() {
    use futures_util::FutureExt as _;
    use mongodb::bson::{doc, Document};
    let (mongo, name, _) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let receipts = mongo
        .database(&name)
        .collection::<Document>("poke_receipts");
    let (_, instances) = cluster(1).await;
    let (_, lanes) = poke::tests::configure(&instances[0]).await;
    let mut session = mongo.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    receipts
        .insert_one(doc! {"_id": "aborted-operation"})
        .session(&mut session)
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    assert!(receipts
        .find_one(doc! {"_id": "aborted-operation"})
        .await
        .unwrap()
        .is_none());
    assert!(lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    mongo.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_poke_is_recovered_within_three_seconds() {
    use cma_am_auth::auth::service_authorization::RetirementWake;
    use mongodb::bson::{doc, Document};
    use tokio::sync::watch;

    let (mongo, name, writer) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let reader = Arc::new(
        crate::store::MongoSandboxStore::open(&mongo, &name)
            .await
            .unwrap(),
    );
    let (stop, shutdown) = watch::channel(false);
    let scanner = crate::sandbox::SandboxScheduler::for_retirement_wakes(reader).spawn(shutdown);
    let rows = mongo
        .database(&name)
        .collection::<Document>("sandbox_admissions");

    for owner in ["initial-scan", "lost-poke"] {
        // These are independent store handles. The writer's Notify never
        // reaches the reader and no peer Poke accompanies the persisted work.
        writer
            .wake_retirement(&layer2_core::SubjectId::new(owner))
            .await
            .unwrap();
        let filter = doc! {
            "_id": {"retirement_wake_owner": owner},
            "retirement_wake": {"$exists": true},
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            while rows.find_one(filter.clone()).await.unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the periodic scheduler recovered a missed post-commit hint");
    }

    stop.send(true).unwrap();
    scanner.await.unwrap();
    mongo.database(&name).drop().await.unwrap();
}
